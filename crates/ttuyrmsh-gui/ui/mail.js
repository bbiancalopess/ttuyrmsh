// E-mail as chats: the list's "E-mail" tab shows your folders as sections
// (the inbox split in conversations and notices), each thread a row; a
// thread opens as a conversation, each message a line with only what it
// added. Read only for now: opening a thread marks it read, as Outlook.
// New mail comes from Outlook web's channel ("mail", from mail.rs).

"use strict";

const mailbox = {
  on: false,
  folders: null, // [{id, name, well_known, unread, total}]
  threads: new Map(), // folder id → rows, or a promise while read
  errors: new Map(), // folder id → what went wrong
  open: null, // {row, folder}
  shut: new Set(JSON.parse(localStorage.getItem("mailShut") || '["notices"]')),
  opened: new Set(JSON.parse(localStorage.getItem("mailOpened") || "[]")), // folders you unfolded
};

const inboxOf = () => (mailbox.folders || []).find((f) => f.well_known === "inbox");

function mailSections() {
  const inbox = inboxOf();
  const out = [];
  if (inbox) {
    out.push({ id: "inbox", name: inbox.name, folder: inbox.id, keep: (r) => !r.notice, icon: "envelope-simple", f: inbox });
    out.push({ id: "notices", name: t("Notices"), folder: inbox.id, keep: (r) => r.notice, icon: "megaphone" });
  }
  const known = { sentitems: "paper-plane-right", deleteditems: "trash" };
  // the inbox's own folders (where rules file most mail) start open; the
  // rest, folded until you open them
  let underInbox = false;
  for (const f of mailbox.folders || []) {
    if (!f.depth) underInbox = f.well_known === "inbox";
    if (f.well_known === "inbox" || f.well_known === "drafts") continue;
    out.push({ id: f.id, name: f.name, folder: f.id, keep: () => true, icon: known[f.well_known] || "folder-simple", lazy: !underInbox, depth: f.depth, f });
  }
  return out;
}

// a folder other than the inbox starts folded: read when unfolded
const mailShut = (s) => mailbox.shut.has(s.id) || (s.lazy && !mailbox.opened.has(s.id));

async function loadFolders() {
  try {
    mailbox.folders = await invoke("mail_folders");
    mailbox.errors.delete("folders");
  } catch (e) {
    mailbox.errors.set("folders", String(e));
  }
  drawMailCount();
  if (mailbox.on) drawMailList();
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
    .then(() => mailbox.on && drawMailList());
  if (!Array.isArray(mailbox.threads.get(folder))) mailbox.threads.set(folder, p);
  return p;
}

function drawMailCount() {
  const inbox = inboxOf();
  const n = inbox ? inbox.unread : 0;
  $("mail-n").hidden = !n;
  $("mail-n").textContent = n > 99 ? "99+" : n;
}

function mailRow(r, folder) {
  const open = mailbox.open && mailbox.open.row.conversation === r.conversation;
  const li = el("li", "chat" + (r.unread ? " unread" : "") + (open ? " on" : ""));
  li.setAttribute("role", "option");
  li.row = r;
  li.folder = folder;
  const who = r.people.length ? r.people[0] : t("You");
  const name = el("span", "name");
  if (r.important) name.appendChild(el("span", "bang", "!"));
  name.appendChild(el("span", "t", r.subject));
  if (r.count > 1) name.appendChild(el("span", "count", ` ${r.count}`));
  if (r.attachments) name.appendChild(icon("paperclip"));
  if (r.flagged) name.appendChild(icon("flag"));
  const lead = r.mine ? t("You") : who;
  const prev = el("span", "prev", r.preview.trim() ? `${lead}: ${r.preview}` : lead);
  // Outlook's categories, as a chat's #tags
  for (const c of r.categories) prev.prepend(el("span", "tag", c));
  li.append(avatar(who, "one", null, r.emails[0]), name, el("span", "when", listTime(r.ms)), prev);
  return li;
}

function drawMailList() {
  const ul = $("mail-list");
  const frag = document.createDocumentFragment();
  if (!mailbox.folders) {
    const e = mailbox.errors.get("folders");
    ul.replaceChildren(el("li", "nothing", e ? t("Could not read your e-mail: {0}", [e]) : t("Loading…")));
    return;
  }
  for (const s of mailSections()) {
    const rows = mailbox.threads.get(s.folder);
    const list = Array.isArray(rows) ? rows.filter(s.keep) : [];
    const shut = mailShut(s);
    // as Outlook's: the folder's unread count, read or not (the inbox's
    // split: what the rows say once read)
    const counted = Array.isArray(rows) ? list.filter((r) => r.unread).length : 0;
    const unread = s.id === "inbox" || s.id === "notices" ? counted || (s.id === "inbox" && !Array.isArray(rows) && s.f ? s.f.unread : 0) : s.f ? s.f.unread : counted;
    const head = el("li", "sec" + (shut ? " shut" : "") + (unread ? " unread" : "") + (s.depth ? " sub" : ""));
    if (s.depth) head.style.paddingLeft = `${s.depth * 14}px`;
    head.dataset.sec = s.id;
    head.appendChild(icon("caret-down"));
    head.appendChild(Object.assign(icon(s.icon), { classList: "ico own" }));
    head.appendChild(el("span", "t", s.name));
    if (unread) head.appendChild(el("b", "n", String(unread)));
    frag.appendChild(head);
    if (shut) continue;
    if (!Array.isArray(rows)) {
      const e = mailbox.errors.get(s.folder);
      frag.appendChild(el("li", "nothing", e ? t("Could not read this folder: {0}", [e]) : t("Loading…")));
      if (!(rows instanceof Promise) && !e) loadThreads(s.folder);
      continue;
    }
    if (!list.length) frag.appendChild(el("li", "nothing", t("Nothing here")));
    for (const r of list) {
      const li = mailRow(r, s.folder);
      if (s.depth) li.style.marginLeft = `${s.depth * 14}px`;
      frag.appendChild(li);
    }
  }
  ul.replaceChildren(frag);
}

$("mail-list").addEventListener("click", (e) => {
  const li = e.target.closest(".chat");
  if (li) return openThread(li.row, li.folder);
  const sec = e.target.closest(".sec");
  if (!sec) return;
  const s = mailSections().find((x) => x.id === sec.dataset.sec);
  if (!s) return;
  if (mailShut(s)) {
    mailbox.shut.delete(s.id);
    if (s.lazy) mailbox.opened.add(s.id);
  } else {
    mailbox.shut.add(s.id);
    mailbox.opened.delete(s.id);
  }
  localStorage.setItem("mailShut", JSON.stringify([...mailbox.shut]));
  localStorage.setItem("mailOpened", JSON.stringify([...mailbox.opened]));
  drawMailList();
});

function setMailMode(on) {
  mailbox.on = on;
  document.body.classList.toggle("mail-mode", on);
  $("mode-chat").classList.toggle("on", !on);
  $("mode-mail").classList.toggle("on", on);
  if (on) {
    if (typeof closeSide === "function") closeSide();
    if (!mailbox.folders) loadFolders().then(() => inboxOf() && loadThreads(inboxOf().id, true));
    else if (inboxOf()) loadThreads(inboxOf().id, true);
    drawMailList();
  }
  tellViewing();
}

// a link in an e-mail opens in your browser, not in the window
$("mail-msgs").addEventListener("click", (e) => {
  const a = e.target.closest("a[href]");
  if (!a) return;
  e.preventDefault();
  invoke("open_url", { url: a.href }).catch((err) => toast(String(err)));
});

$("mode-chat").addEventListener("click", () => setMailMode(false));
$("mode-mail").addEventListener("click", () => setMailMode(true));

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

async function openThread(r, folder) {
  mailbox.open = { row: r, folder };
  for (const li of $("mail-list").querySelectorAll(".chat")) li.classList.toggle("on", li.row === r);
  $("mail-empty").hidden = true;
  $("mailconv").hidden = false;
  $("mail-title").textContent = r.subject;
  for (const c of r.categories) $("mail-title").appendChild(el("span", "tag", c));
  $("mail-sub").textContent = r.people.join(", ");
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
    const inbox = inboxOf();
    if (inbox && folder === inbox.id) inbox.unread = Math.max(0, inbox.unread - r.unread);
    r.unread = 0;
    drawMailCount();
    drawMailList();
  }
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

// new mail, or a change to one: the inbox again, and the open thread
let mailTimer = null;
const mailDue = new Set();
function mailNews(n) {
  mailDue.add(n.conversation);
  clearTimeout(mailTimer);
  // the same message comes a few times as the server fills it in
  mailTimer = setTimeout(() => {
    const convs = new Set(mailDue);
    mailDue.clear();
    const inbox = inboxOf();
    if (inbox && mailbox.threads.has(inbox.id)) loadThreads(inbox.id, true);
    if (mailbox.open && convs.has(mailbox.open.row.conversation)) {
      invoke("mail_thread", { conversation: mailbox.open.row.conversation }).then((got) => mailbox.open && drawThread(got)).catch(() => {});
    }
  }, 1500);
}

// without Outlook's channel: the inbox again every minute, while in view
let mailPushed = false;
setInterval(() => {
  const inbox = inboxOf();
  if (LIVE && !mailPushed && mailbox.on && inbox && document.hasFocus()) loadThreads(inbox.id, true);
}, 60e3);

if (LIVE) {
  $("mode-mail").hidden = false;
  listen("mail_push", ({ payload: up }) => (mailPushed = up));
  listen("mail", ({ payload }) => mailNews(payload));
  listen("mail_count", ({ payload: [folder, unread] }) => {
    const f = (mailbox.folders || []).find((x) => x.id === folder);
    if (!f) return;
    f.unread = unread;
    drawMailCount();
  });
  // the tab's count, a moment after the chats
  setTimeout(loadFolders, 4000);
}
