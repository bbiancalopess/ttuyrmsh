// E-mail in the chat list: each folder a section (an envelope beside its
// name), in the same accordion as the chats' (app.js, drawChats): the
// inbox, the folders inside it, your own; not Sent, Drafts, Deleted or
// Junk (your replies show in their threads). A thread opens as a
// conversation, each message a line with only what it added. Read only for
// now: opening a thread marks it read, as Outlook. New mail comes from
// Outlook web's channel ("mail", from mail.rs).

"use strict";

const mailbox = {
  folders: null, // [{id, name, well_known, unread, total, depth}]
  threads: new Map(), // folder id → rows, or a promise while read
  errors: new Map(), // folder id → what went wrong
  open: null, // {row, folder}
};

const MAIL_SKIP = new Set(["sentitems", "drafts", "deleteditems", "junkemail"]);

// the folders as sections, for drawChats: {key, draw(frag, open)}
function mailSections() {
  if (!LIVE) return [];
  if (!mailbox.folders) {
    const e = mailbox.errors.get("folders");
    return e ? [{ key: "mail:", draw: (frag) => frag.appendChild(el("li", "nothing", t("Could not read your e-mail: {0}", [e]))) }] : [];
  }
  // a folder inside a skipped one goes too (Deleted Items' own)
  const out = [];
  let skipDepth = null;
  for (const f of mailbox.folders) {
    if (skipDepth !== null && f.depth > skipDepth) continue;
    skipDepth = MAIL_SKIP.has(f.well_known) ? f.depth : null;
    if (skipDepth !== null) continue;
    out.push({ key: "mail:" + f.id, draw: (frag, open) => drawFolder(frag, f, open) });
  }
  return out;
}

function drawFolder(frag, f, open) {
  const rows = mailbox.threads.get(f.id);
  const unread = f.unread;
  const head = el("li", "sec mail" + (open ? "" : " shut") + (unread && !open ? " unread" : ""));
  head.dataset.sec = "mail:" + f.id;
  head.appendChild(icon("caret-down"));
  head.appendChild(Object.assign(icon("envelope-simple"), { classList: "ico kind" }));
  // a folder inside another: its parent's name before, dim
  const parent = f.depth ? parentOf(f) : null;
  if (parent) head.appendChild(el("span", "up", parent.name + " ›"));
  head.appendChild(el("span", "t", f.name));
  if (unread && !open) head.appendChild(el("span", "count", unread > 99 ? "99+" : String(unread)));
  frag.appendChild(head);
  if (!open) return;
  if (!Array.isArray(rows)) {
    const e = mailbox.errors.get(f.id);
    frag.appendChild(el("li", "nothing", e ? t("Could not read this folder: {0}", [e]) : t("Loading…")));
    if (!(rows instanceof Promise) && !e) loadThreads(f.id);
  } else {
    if (!rows.length) frag.appendChild(el("li", "nothing", t("Nothing here")));
    for (const r of rows) frag.appendChild(mailRow(r, f.id));
  }
  frag.appendChild(el("li", "fill"));
}

function parentOf(f) {
  const all = mailbox.folders;
  const i = all.indexOf(f);
  for (let j = i - 1; j >= 0; j--) if (all[j].depth < f.depth) return all[j];
  return null;
}

async function loadFolders() {
  try {
    mailbox.folders = await invoke("mail_folders");
    mailbox.errors.delete("folders");
  } catch (e) {
    mailbox.errors.set("folders", String(e));
  }
  drawChats();
}

async function loadThreads(folder, fresh) {
  if (mailbox.threads.get(folder) instanceof Promise && !fresh) return mailbox.threads.get(folder);
  const p = invoke("mail_threads", { folder, top: 80 })
    .then((rows) => {
      mailbox.threads.set(folder, rows);
      mailbox.errors.delete(folder);
    })
    .catch((e) => {
      if (!Array.isArray(mailbox.threads.get(folder))) mailbox.threads.delete(folder);
      mailbox.errors.set(folder, String(e));
    })
    .then(() => drawChats());
  if (!Array.isArray(mailbox.threads.get(folder))) mailbox.threads.set(folder, p);
  return p;
}

function mailRow(r, folder) {
  const open = mailbox.open && mailbox.open.row.conversation === r.conversation;
  const li = el("li", "chat mail" + (r.unread ? " unread" : "") + (open ? " on" : ""));
  li.setAttribute("role", "option");
  li.row = r;
  li.folder = folder;
  const who = r.people.length ? r.people[0] : t("You");
  const name = el("span", "name");
  if (r.important) name.appendChild(el("span", "bang", "!"));
  name.appendChild(el("span", "t", r.subject));
  if (r.count > 1) name.appendChild(el("span", "n", String(r.count)));
  if (r.attachments) name.appendChild(icon("paperclip"));
  if (r.flagged) name.appendChild(icon("flag"));
  const lead = r.mine ? t("You") : who;
  const prev = el("span", "prev", r.preview.trim() ? `${lead}: ${r.preview}` : lead);
  li.append(avatar(who, "one", null, r.emails[0]), name, el("span", "when", listTime(r.ms)), prev);
  return li;
}

// who is in a thread: the sender and everyone it went to
const mailPeople = (m) => new Set([m.sender, ...m.to, ...m.cc].filter(Boolean));

// the first message: who it went to ("Para: Ana, Bia · Cc: Caio")
function mailTo(m) {
  const parts = [];
  if (m.to.length) parts.push(t("To: {0}", [m.to.join(", ")]));
  if (m.cc.length) parts.push(t("Cc: {0}", [m.cc.join(", ")]));
  return parts.join(" · ");
}

function mailLine(text, iconName) {
  const line = el("div", "event");
  line.append(icon(iconName), el("span", "what", text));
  return line;
}

function markMailRows() {
  const c = mailbox.open && mailbox.open.row.conversation;
  for (const li of $("chats").querySelectorAll(".chat.mail")) li.classList.toggle("on", li.row.conversation === c);
}

async function openThread(r, folder) {
  closeResults();
  closePanel();
  closeSide();
  // the chat that was open steps aside (its draft kept)
  if (current) {
    if (schedAt) clearSched();
    stashDraft(current);
    current = null;
    for (const li of $("chats").querySelectorAll(".chat.on")) li.classList.remove("on");
  }
  mailbox.open = { row: r, folder };
  markMailRows();
  $("conv").hidden = true;
  $("empty").hidden = true;
  $("mailconv").hidden = false;
  $("mail-title").textContent = r.subject;
  $("mail-avatar").replaceWith(Object.assign(avatar(r.people[0] || r.subject, "one", null, r.emails[0]), { id: "mail-avatar" }));
  $("mail-msgs").replaceChildren(el("div", "nothing", t("Loading…")));
  tellViewing();
  let got;
  try {
    got = await invoke("mail_thread", { conversation: r.conversation });
  } catch (e) {
    if (mailbox.open && mailbox.open.row === r) $("mail-msgs").replaceChildren(el("div", "nothing", t("Could not read this e-mail: {0}", [String(e)])));
    return;
  }
  if (!mailbox.open || mailbox.open.row !== r) return;
  drawThread(got);
  // read now, here and in Outlook
  if (r.unread) {
    const f = (mailbox.folders || []).find((x) => x.id === folder);
    if (f) f.unread = Math.max(0, f.unread - r.unread);
    r.unread = 0;
    drawChats();
  }
}

// a chat, the search or a panel takes the place of the open thread
function closeMail() {
  if (!mailbox.open) return;
  mailbox.open = null;
  $("mailconv").hidden = true;
  $("empty").hidden = false;
  markMailRows();
}

function drawThread(got) {
  const frag = document.createDocumentFragment();
  let people = null, last = null, day = null;
  for (const m of got) {
    const d = new Date(m.ms);
    if (!day || !sameDay(day, d)) frag.appendChild(el("div", "day", dayLabel(d)));
    day = d;
    // as a chat's "Ana added Caio": only when people come in or leave
    const now = mailPeople(m);
    if (!people) {
      const to = mailTo(m);
      if (to) frag.appendChild(mailLine(to, "users-three"));
    } else {
      const came = [...now].filter((p) => !people.has(p)), left = [...people].filter((p) => !now.has(p));
      if (came.length) frag.appendChild(mailLine(t("{0} came into the e-mail", [came.join(", ")]), "users-three"));
      if (left.length) frag.appendChild(mailLine(t("{0} left the e-mail", [left.join(", ")]), "users-three"));
    }
    people = now;
    const first = !last || last.email !== m.email || m.ms - last.ms > 10 * 60e3;
    const row = drawMessage({ id: "mail:" + m.id, mine: m.mine, sender: m.sender, sender_mri: m.email, ms: m.ms, html: m.html || "<p></p>", reactions: [], files: [], links: [] }, first);
    row.classList.add("mail");
    row.querySelectorAll("[data-acts]").forEach((b) => b.removeAttribute("data-acts"));
    if (m.attachments) row.querySelector(".bubble").appendChild(el("div", "mail-att", t("📎 Has attachments (open it in Outlook for now)")));
    const wrap = el("div", "item");
    wrap.appendChild(row);
    frag.appendChild(wrap);
    last = m;
  }
  const box = $("mail-msgs");
  box.replaceChildren(frag);
  const scroller = box.closest(".messages");
  scroller.scrollTop = scroller.scrollHeight;
}

// a link in an e-mail opens in your browser, not in the window
$("mail-msgs").addEventListener("click", (e) => {
  const a = e.target.closest("a[href]");
  if (!a) return;
  e.preventDefault();
  invoke("open_url", { url: a.href }).catch((err) => toast(String(err)));
});

// new mail, or a change to one: the folder again, and the open thread
let mailTimer = null;
const mailDue = new Set();
function mailNews(n) {
  mailDue.add(n.folder);
  clearTimeout(mailTimer);
  // the same message comes a few times as the server fills it in
  mailTimer = setTimeout(() => {
    const folders = new Set(mailDue);
    mailDue.clear();
    for (const f of folders) if (mailbox.threads.has(f)) loadThreads(f, true);
    if (mailbox.open && n.conversation === mailbox.open.row.conversation) {
      invoke("mail_thread", { conversation: mailbox.open.row.conversation }).then((got) => mailbox.open && drawThread(got)).catch(() => {});
    }
  }, 1500);
}

// without Outlook's channel: the open folder again every minute
let mailPushed = false;
setInterval(() => {
  const f = openSec && openSec.startsWith("mail:") ? openSec.slice(5) : null;
  if (LIVE && !mailPushed && f && document.hasFocus()) loadThreads(f, true);
}, 60e3);

if (LIVE) {
  listen("mail_push", ({ payload: up }) => (mailPushed = up));
  listen("mail", ({ payload }) => mailNews(payload));
  listen("mail_count", ({ payload: [folder, unread] }) => {
    const f = (mailbox.folders || []).find((x) => x.id === folder);
    if (!f || f.unread === unread) return;
    f.unread = unread;
    drawChats();
  });
  // after the chats are drawn
  setTimeout(loadFolders, 1500);
}
