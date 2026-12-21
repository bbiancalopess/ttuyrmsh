// E-mail in the chat list, as the chats' sections are: each of your mail
// folders is a section by its own name (no emoji, as the chats' sections
// show none), and the rest of the inbox is "E-mails", as the chats in no
// section are "Chats". Not Sent, Drafts, Deleted or Scheduled (your
// replies show in their threads); Archive and Junk only when not empty.
// A section's rows come 60 messages at a time as you scroll. A thread
// opens as a conversation, each message a line with only what it added. Read only for now: opening a
// thread marks it read, as Outlook. New mail comes from Outlook web's
// channel ("mail", from mail.rs).

"use strict";

const mailbox = {
  folders: null, // [{id, name, well_known, unread, total, depth}]
  threads: new Map(), // folder id → rows, or a promise while read
  paged: new Map(), // folder id → {skip, done, busy}
  errors: new Map(), // folder id → what went wrong
  open: null, // {row, folder}
};

const MAIL_PAGE = 60;
// Outlook's own folders, not where you file mail (with what is inside them)
const MAIL_SKIP = new Set(["sentitems", "drafts", "deleteditems", "scheduled"]);
// these show only while they have something
const MAIL_IF_ANY = new Set(["archive", "junkemail"]);
const MAIL_SKIP_NAMES = new Set(["Adiado", "Scheduled", "Anotações", "Notes", "Notas", "Pastas de Pesquisa", "Search Folders", "Carpetas de búsqueda"]);

// "⏰ Acompanhar" → "Acompanhar"
const plainName = (n) => n.replace(/^[^\p{L}\p{N}]+/u, "").trim() || n;

// the folders as sections, for drawChats: {key, head(open), rows(ul), more()}
function mailSections() {
  if (!LIVE || !mailbox.folders) return [];
  const out = [];
  let skipDepth = null;
  let inbox = null;
  for (const f of mailbox.folders) {
    if (skipDepth !== null && f.depth > skipDepth) continue;
    const skip = MAIL_SKIP.has(f.well_known) || (MAIL_IF_ANY.has(f.well_known) && !f.total) || (!f.well_known && MAIL_SKIP_NAMES.has(plainName(f.name)));
    skipDepth = skip ? f.depth : null;
    if (skipDepth !== null) continue;
    if (f.well_known === "inbox") inbox = f;
    else out.push(mailSection(f, plainName(f.name)));
  }
  out.sort((a, b) => a.name.localeCompare(b.name));
  // the rest, as the chats': last
  if (inbox) out.push(mailSection(inbox, t("E-mails")));
  return out;
}

function mailSection(f, name) {
  const key = "mail:" + f.id;
  return {
    key,
    name,
    head: (open) => {
      const unread = f.unread;
      const head = el("li", "sec" + (open ? "" : " shut") + (unread && !open ? " unread" : ""));
      head.dataset.sec = key;
      head.appendChild(icon("caret-down"));
      if (icons[key]) head.appendChild(Object.assign(icon(icons[key]), { classList: "ico own" }));
      head.appendChild(el("span", "t", name));
      if (LIVE) {
        const more = el("button", "icon-btn more");
        more.title = t("More options");
        more.appendChild(icon("dots-three"));
        head.appendChild(more);
      }
      if (unread && !open) head.appendChild(el("span", "count", unread > 99 ? "99+" : String(unread)));
      return head;
    },
    rows: (ul) => {
      const rows = mailbox.threads.get(f.id);
      if (!Array.isArray(rows)) {
        const e = mailbox.errors.get(f.id);
        ul.appendChild(el("li", "nothing", e ? t("Could not read this folder: {0}", [e]) : t("Loading…")));
        if (!(rows instanceof Promise) && !e) loadThreads(f.id);
        return;
      }
      if (!rows.length) ul.appendChild(el("li", "nothing", t("Nothing here")));
      for (const r of rows) ul.appendChild(mailRow(r, f.id));
      const p = mailbox.paged.get(f.id);
      if (p && p.busy) ul.appendChild(el("li", "nothing", t("Loading…")));
    },
    more: () => moreThreads(f.id),
  };
}

// a mail section's menu: its icon (only here)
function mailSectionMenu(key, anchor) {
  showMenu([{ icon: icons[key] || "smiley-sticker", label: t("Icon"), sub: () => iconGrid(key) }], anchor);
}

async function loadFolders() {
  try {
    mailbox.folders = await invoke("mail_folders");
    mailbox.errors.delete("folders");
  } catch (e) {
    mailbox.errors.set("folders", String(e));
    console.warn("mail folders", e);
  }
  drawChats();
}

// the newest page; on news, it takes the place of the newest rows and the
// older pages read so far stay
async function loadThreads(folder, fresh) {
  if (mailbox.threads.get(folder) instanceof Promise && !fresh) return mailbox.threads.get(folder);
  const p = invoke("mail_threads", { folder, top: MAIL_PAGE, skip: 0 })
    .then((rows) => {
      const had = mailbox.threads.get(folder);
      const here = new Set(rows.map((r) => r.conversation));
      mailbox.threads.set(folder, Array.isArray(had) ? rows.concat(had.filter((r) => !here.has(r.conversation))) : rows);
      if (!mailbox.paged.has(folder)) mailbox.paged.set(folder, { skip: MAIL_PAGE, done: rows.length === 0, busy: false });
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

// the next page, as you scroll near the end
async function moreThreads(folder) {
  const p = mailbox.paged.get(folder);
  const rows = mailbox.threads.get(folder);
  if (!p || p.done || p.busy || !Array.isArray(rows)) return;
  p.busy = true;
  try {
    const got = await invoke("mail_threads", { folder, top: MAIL_PAGE, skip: p.skip });
    p.skip += MAIL_PAGE;
    p.done = got.length === 0;
    // a thread across two pages: one row, its counts summed
    const by = new Map(rows.map((r) => [r.conversation, r]));
    for (const r of got) {
      const was = by.get(r.conversation);
      if (was) {
        was.count += r.count;
        was.unread += r.unread;
      } else rows.push(r);
    }
  } catch (e) {
    toast(t("Could not read this folder: {0}", [String(e)]));
  }
  p.busy = false;
  drawChats();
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
