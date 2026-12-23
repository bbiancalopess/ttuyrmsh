// E-mail in its own block under the chats, in sections as theirs: each of your mail
// folders is a section by its own name (no emoji, as the chats' sections
// show none), and the rest of the inbox is "E-mails", as the chats in no
// section are "Chats". Not Sent, Drafts, Deleted or Scheduled (your
// replies show in their threads); Archive and Junk only when not empty.
// A section's rows come 60 messages at a time as you scroll. A thread
// opens as a conversation, each message a line with only what it added;
// you answer or forward it from the chat's message box, which moves under
// it with To, Cc and Bcc lines. Opening a thread marks it read, as
// Outlook. New mail comes from Outlook web's channel ("mail", from
// mail.rs).

"use strict";

const mailbox = {
  folders: null, // [{id, name, well_known, unread, total, depth}]
  threads: new Map(), // folder id → rows, or a promise while read
  paged: new Map(), // folder id → {skip, done, busy}
  shown: new Map(), // folder id → how many rows it shows (a page at a time)
  errors: new Map(), // folder id → what went wrong
  open: null, // {row, folder}
  saved: null, // your saved (flagged) e-mails, as mail_saved lists them
};

// the block's Saved: read with the folders and after a save or a removal
async function loadMailSaved() {
  if (!LIVE || !featureOn("mail")) return;
  try {
    mailbox.saved = await invoke("mail_saved");
  } catch (e) {
    console.warn("mail saved", e);
    return;
  }
  for (const id of [...savedIds]) if (id.startsWith("mail:")) savedIds.delete(id);
  for (const s of mailbox.saved) savedIds.add("mail:" + s.id);
  mailReminders = mailbox.saved.filter((s) => s.reminder_ms);
  setReminders();
  drawMail();
}

// the saved ones as a section, first, while there are any
function savedMailSection() {
  const key = "mail:saved";
  return {
    key,
    name: t("Saved"),
    saved: true,
    head: (open) => {
      const head = el("li", "sec" + (open ? "" : " shut"));
      head.dataset.sec = key;
      head.appendChild(icon("caret-down"));
      head.appendChild(Object.assign(icon("bookmark-simple"), { classList: "ico svc" }));
      head.appendChild(el("span", "t", t("Saved")));
      if (!open) head.appendChild(el("span", "count", String(mailbox.saved.length)));
      return head;
    },
    rows: (ul) => {
      const list = mailbox.saved.slice().sort((a, b) => (a.reminder_ms || Infinity) - (b.reminder_ms || Infinity) || b.ms - a.ms);
      for (const s of list) ul.appendChild(savedMailLi(s));
    },
  };
}

// rows a folder shows at first, and more each "Show more"
const MAIL_SHOWN = 15;
// Outlook's own folders, not where you file mail (with what is inside them)
const MAIL_SKIP = new Set(["sentitems", "drafts", "deleteditems", "scheduled"]);
// these show only while they have something
const MAIL_IF_ANY = new Set(["archive", "junkemail"]);
// and by name, for one of those made again elsewhere ("Itens Enviados" in the inbox)
const MAIL_SKIP_NAMES = new Set([
  "Adiado", "Scheduled", "Anotações", "Notes", "Notas", "Pastas de Pesquisa", "Search Folders", "Carpetas de búsqueda",
  "Itens Enviados", "Sent Items", "Elementos enviados", "Rascunhos", "Drafts", "Borradores", "Itens Excluídos", "Deleted Items",
  "Elementos eliminados", "Caixa de Saída", "Outbox", "Bandeja de salida",
]);

// the folders you chose to see or not (the block's … menu): Outlook's own
// by their well-known name, the others by id; one not chosen goes by the
// rules above
const mailShow = JSON.parse(localStorage.getItem("mailShow") || "{}");
const showKey = (f) => f.well_known || f.id;

// "⏰ Acompanhar" → "Acompanhar"
const plainName = (n) => n.replace(/^[^\p{L}\p{N}]+/u, "").trim() || n;

// the folders as sections, for drawChats: {key, head(open), rows(ul), more()}
function mailSections() {
  if (!LIVE || !mailbox.folders || !featureOn("mail")) return [];
  const out = [];
  let skipDepth = null;
  let inbox = null;
  for (const f of mailbox.folders) {
    if (skipDepth !== null && f.depth > skipDepth) continue;
    // hidden by your choice: only it (what is inside it keeps its own)
    if (showKey(f) in mailShow && !mailShow[showKey(f)]) {
      skipDepth = null;
      continue;
    }
    const skip = showKey(f) in mailShow
      ? false
      : MAIL_SKIP.has(f.well_known) || (MAIL_IF_ANY.has(f.well_known) && !f.total) || (!f.well_known && MAIL_SKIP_NAMES.has(plainName(f.name)));
    skipDepth = skip ? f.depth : null;
    if (skipDepth !== null) continue;
    if (f.well_known === "inbox") inbox = f;
    else out.push(mailSection(f, plainName(f.name)));
  }
  out.sort((a, b) => a.name.localeCompare(b.name));
  // the rest, as the chats': last
  if (inbox) out.push(Object.assign(mailSection(inbox, t("Inbox")), { inbox: true }));
  if (mailbox.saved && mailbox.saved.length) out.unshift(savedMailSection());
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
      tintHead(head, key);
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
      // a page at a time: a big folder doesn't push the others away
      const n = mailbox.shown.get(f.id) || MAIL_SHOWN;
      const page = rows.slice(0, n);
      if (!page.length) ul.appendChild(el("li", "nothing", t("Nothing here")));
      for (const r of page) ul.appendChild(mailRow(r, f.id));
      const p = mailbox.paged.get(f.id);
      if (p && p.busy) ul.appendChild(el("li", "nothing", t("Loading…")));
      else if (p && p.more) {
        const li = el("li", "more-rows");
        const b = el("button", "link", t("Show more"));
        b.addEventListener("click", () => moreThreads(f.id));
        li.appendChild(b);
        ul.appendChild(li);
      }
    },
    more: () => moreThreads(f.id),
    unread: () => f.unread,
  };
}

// the list folded to a strip: a folder's threads come out of its button
FLY.mail = (id) => {
  const f = (mailbox.folders || []).find((x) => x.id === id);
  if (!f) return null;
  const rows = mailbox.threads.get(id);
  const ul = el("ul", "fly-chats");
  if (Array.isArray(rows)) {
    if (rows.length) ul.append(...rows.map((r) => mailRow(r, id)));
    else ul.appendChild(el("li", "nothing", t("Nothing here")));
  } else {
    ul.appendChild(el("li", "nothing", t("Loading…")));
    loadThreads(id).then(() => flyKey === "mail:" + id && fillFly());
  }
  ul.addEventListener("click", (e) => {
    if (e.target.closest(".chat")) closeFly();
    chatClick(e);
  });
  ul.addEventListener("contextmenu", (e) => {
    const li = e.target.closest(".chat.mail");
    if (!li) return;
    e.preventDefault();
    mailMenu(li, { x: e.clientX, y: e.clientY });
  });
  return [el("h3", null, mailSections().find((m) => m.key === "mail:" + id)?.name || plainName(f.name)), ul];
};

// a mail section's menu: all read, its icon (only here)
function mailSectionMenu(key, anchor) {
  const f = (mailbox.folders || []).find((x) => "mail:" + x.id === key);
  showMenu([
    { icon: "checks", label: t("Mark all as read"), off: !f || !f.unread, act: () => allRead(f) },
    { icon: "pencil-line", label: t("Rename folder…"), off: !f || !!f.well_known, act: () => renameFolder(f) },
    "-",
    { icon: "pencil-simple", label: t("Edit section…"), off: !f, act: () => sectionDialog({ kind: "mail", folder: f, name: mailSections().find((m) => m.key === key)?.name || plainName(f.name) }) },
  ], anchor);
}

// the folder's own name, in Outlook (a section's name here is apart)
function renameFolder(f) {
  modal(t("Rename folder"), (card, close) => {
    const input = Object.assign(el("input", "field"), { value: f.name });
    card.append(input, el("p", "hint", t("In Outlook too: the folder is renamed there.")));
    const go = async () => {
      const name = input.value.trim();
      if (!name || name === f.name) return close();
      close();
      const was = f.name;
      f.name = name;
      drawChats();
      try {
        await invoke("mail_rename_folder", { id: f.id, name });
        toast(t("Saved in Outlook"));
      } catch (e) {
        f.name = was;
        drawChats();
        toast(t("Outlook did not take it: {0}", [String(e).replace(/^[^:]+: (\d+ )?/, "")]));
      }
    };
    buttons(card, close, t("Rename"), go);
    input.addEventListener("keydown", (e) => e.key === "Enter" && go());
    setTimeout(() => (input.focus(), input.select()));
  });
}

async function allRead(f) {
  const was = f.unread, rows = mailbox.threads.get(f.id);
  const had = Array.isArray(rows) ? rows.map((r) => r.unread) : [];
  f.unread = 0;
  if (Array.isArray(rows)) for (const r of rows) r.unread = 0;
  drawChats();
  try {
    await invoke("mail_all_read", { folder: f.id });
  } catch (e) {
    f.unread = was;
    if (Array.isArray(rows)) rows.forEach((r, i) => (r.unread = had[i]));
    drawChats();
    toast(t("Couldn't save: {0}", { 0: e }));
  }
}

// ---- looking after the inbox: a thread read or not, flagged, moved -------

// where a thread can go: the sections' folders, and Archive
function mailPlaces(from) {
  const out = mailSections().map((m) => ({ id: m.key.slice(5), name: m.name }));
  const arch = (mailbox.folders || []).find((x) => x.well_known === "archive");
  if (arch && !out.some((x) => x.id === arch.id)) out.push({ id: arch.id, name: plainName(arch.name) });
  return out.filter((x) => x.id !== from);
}

function mailMenu(li, anchor) {
  const r = li.row, folder = li.folder;
  showMenu([
    r.unread ? { icon: "envelope-open", label: t("Mark as read"), act: () => mailDo(r, folder, "read") } : { icon: "envelope-simple", label: t("Mark as unread"), act: () => mailDo(r, folder, "unread") },
    r.flagged ? { icon: "flag", label: t("Remove flag"), act: () => mailDo(r, folder, "unflag") } : { icon: "flag", label: t("Flag"), act: () => mailDo(r, folder, "flag") },
    "-",
    { icon: "folder-simple", label: t("Move to"), sub: () => mailPlaces(folder).map((p) => ({ icon: icons["mail:" + p.id] || "folder-simple", label: p.name, act: () => mailDo(r, folder, "move", p.id) })) },
    { icon: "archive", label: t("Archive"), act: () => mailDo(r, folder, "archive") },
    { icon: "trash", label: t("Delete"), danger: true, act: () => mailDo(r, folder, "delete") },
  ], anchor);
}

// at once here, then in Outlook; the folder read again if it says no
async function mailDo(r, folder, act, to) {
  const f = (mailbox.folders || []).find((x) => x.id === folder);
  const rows = mailbox.threads.get(folder);
  const gone = act === "move" || act === "archive" || act === "delete";
  if (act === "read" && r.unread) {
    if (f) f.unread = Math.max(0, f.unread - r.unread);
    r.unread = 0;
  } else if (act === "unread" && !r.unread) {
    if (f) f.unread += 1;
    r.unread = 1;
  } else if (act === "flag" || act === "unflag") r.flagged = act === "flag";
  if (gone) {
    if (Array.isArray(rows)) rows.splice(rows.indexOf(r), 1);
    if (f) f.unread = Math.max(0, f.unread - r.unread);
    // where it went: read again when opened
    const dest = act === "move" ? to : act === "archive" ? (mailbox.folders || []).find((x) => x.well_known === "archive")?.id : null;
    if (dest) {
      mailbox.threads.delete(dest);
      const d = mailbox.folders.find((x) => x.id === dest);
      if (d) d.unread += r.unread;
    }
    if (mailbox.open && mailbox.open.row.conversation === r.conversation) closeMail();
  }
  drawChats();
  try {
    await invoke("mail_act", { folder, conversation: r.conversation, act, to: to || null });
    // the cache follows (what the list reads)
    syncMail(folder);
    if (gone) toast(act === "delete" ? t("Deleted") : act === "archive" ? t("Archived") : t("Moved to {0}", [mailPlaces(null).find((p) => p.id === to)?.name || ""]));
  } catch (e) {
    toast(t("Couldn't save: {0}", { 0: e }));
    syncMail(folder);
    loadFolders();
  }
}

// ---- the block: its sections, or what the filter keeps -------------------
const mailView = { words: "", unread: false, flagged: false, files: false };
const mailFiltered = () => !!(mailView.words || mailView.unread || mailView.flagged || mailView.files);

function drawMail() {
  const on = LIVE && featureOn("mail");
  $("mail-pane").hidden = !on;
  if (!on) return $("mail-list").replaceChildren();
  for (const b of $("mail-chips").children) b.classList.toggle("on", !!mailView[b.dataset.f]);
  const ul = $("mail-list");
  const kept = ul.scrollTop;
  const frag = document.createDocumentFragment();
  if (!mailbox.folders) frag.appendChild(el("li", "nothing", mailbox.errors.get("folders") ? t("Could not read this folder: {0}", [mailbox.errors.get("folders")]) : t("Loading…")));
  else if (mailFiltered()) {
    const rows = mailFound();
    if (rows.length) frag.append(...rows);
    else frag.appendChild(el("li", "nothing", t("Nothing here")));
  } else {
    for (const it of inOrder(mailSections().map((m) => ({ key: m.key, m })))) {
      const open = isOpenSec(it.key, it.m.inbox);
      frag.appendChild(it.m.head(open));
      if (!open) continue;
      const body = el("li", "secbody");
      body.dataset.sec = it.key;
      const rows = el("ul", "rows");
      rows.setAttribute("role", "group");
      it.m.rows(rows);
      body.appendChild(rows);
      frag.appendChild(body);
    }
  }
  ul.replaceChildren(frag);
  ul.scrollTop = kept;
}

// the threads read so far that the filter keeps, newest first; for
// "Unread", folders with unread mail are read now
function mailFound() {
  const f = fold(mailView.words.trim());
  const shown = new Set(mailSections().map((m) => m.key.slice(5)));
  if (mailView.unread) for (const x of mailbox.folders) if (shown.has(x.id) && x.unread && !mailbox.threads.has(x.id)) loadThreads(x.id);
  const out = [];
  for (const [folder, rows] of mailbox.threads) {
    if (!shown.has(folder) || !Array.isArray(rows)) continue;
    for (const r of rows) {
      if ((mailView.unread && !r.unread) || (mailView.flagged && !r.flagged) || (mailView.files && !r.attachments)) continue;
      if (f && !(fold(r.subject).includes(f) || r.people.some((p) => fold(p).includes(f)))) continue;
      out.push([r, folder]);
    }
  }
  out.sort((a, b) => b[0].ms - a[0].ms);
  return out.map(([r, folder]) => mailRow(r, folder));
}

$("mail-list").addEventListener("click", (e) => {
  const sv = e.target.closest(".saved-mail");
  if (sv) return openSavedMail(sv.saved);
  chatClick(e);
  const sec = e.target.closest(".sec");
  if (!sec) return;
  const more = e.target.closest(".more");
  if (more) return mailSectionMenu(sec.dataset.sec, more);
  const m = mailSections().find((x) => x.key === sec.dataset.sec);
  toggleSec(sec.dataset.sec, m ? !!m.inbox : true);
});
$("mail-list").addEventListener("contextmenu", (e) => {
  const li = e.target.closest(".chat.mail");
  const sec = e.target.closest(".sec");
  if (!li && !sec) return;
  e.preventDefault();
  if (li && li.saved) savedMailMenu(li.saved, { x: e.clientX, y: e.clientY });
  else if (li) mailMenu(li, { x: e.clientX, y: e.clientY });
  else if (sec.dataset.sec !== "mail:saved") mailSectionMenu(sec.dataset.sec, { x: e.clientX, y: e.clientY });
});
$("mail-more").addEventListener("click", (e) => {
  const inbox = (mailbox.folders || []).find((x) => x.well_known === "inbox");
  showMenu([
    { icon: "checks", label: t("Mark all as read"), off: !inbox || !inbox.unread, act: () => allRead(inbox) },
    { icon: "arrows-clockwise", label: t("Refresh"), act: () => {
      mailbox.threads.clear();
      loadFolders();
    } },
    // every folder, as Outlook lists them (one inside another, indented)
    { icon: "folder-simple", label: t("Show folders"), off: !mailbox.folders, sub: () => {
      const shown = new Set(mailSections().map((m) => m.key));
      return mailbox.folders.map((f) => {
        const on = shown.has("mail:" + f.id);
        const it = menuItem({ icon: on ? "check" : el("span", "ico"), label: plainName(f.name), act: () => {
          mailShow[showKey(f)] = !on;
          localStorage.setItem("mailShow", JSON.stringify(mailShow));
          drawMail();
        } }, el("div")); // a submenu's row: no submenu of its own
        it.style.paddingLeft = 12 + 16 * f.depth + "px";
        return it;
      });
    } },
    "-",
    { icon: "microsoft-outlook-logo", label: t("Open Outlook on the web"), act: () => invoke("open_url", { url: "https://outlook.office.com/mail/" }).catch((er) => toast(String(er))) },
  ], e.currentTarget);
});
$("mail-find").addEventListener("click", () => {
  const box = $("mail-filters");
  box.hidden = !box.hidden;
  $("mail-find").classList.toggle("on", !box.hidden);
  // closing it takes its words and chips away
  if (box.hidden) {
    $("mail-filter").value = "";
    Object.assign(mailView, { words: "", unread: false, flagged: false, files: false });
  } else $("mail-filter").focus();
  drawMail();
});
$("mail-filter").addEventListener("input", () => {
  mailView.words = $("mail-filter").value;
  drawMail();
});
$("mail-filter").addEventListener("keydown", (e) => e.key === "Escape" && $("mail-find").click());
$("mail-new").addEventListener("click", () => newMail());
for (const b of $("mail-chips").children)
  b.addEventListener("click", () => {
    mailView[b.dataset.f] = !mailView[b.dataset.f];
    drawMail();
  });
// the line between the chats and e-mail drags (double click: as it was)
{
  const h = localStorage.getItem("mailHeight");
  if (h) document.querySelector(".list").style.setProperty("--mail-h", h);
  const box = () => document.querySelector(".list");
  $("mail-grip").addEventListener("pointerdown", (e) => {
    e.preventDefault();
    const r = box().getBoundingClientRect();
    const move = (ev) => box().style.setProperty("--mail-h", Math.round(Math.min(r.height - 200, Math.max(120, r.bottom - ev.clientY))) + "px");
    addEventListener("pointermove", move);
    addEventListener("pointerup", () => {
      removeEventListener("pointermove", move);
      localStorage.setItem("mailHeight", box().style.getPropertyValue("--mail-h"));
    }, { once: true });
  });
  $("mail-grip").addEventListener("dblclick", () => {
    box().style.removeProperty("--mail-h");
    localStorage.removeItem("mailHeight");
  });
}

// a thread dragged onto a mail section's header goes to that folder
let mailDrag = null; // {li, x0, y0, ghost, over}
$("mail-list").addEventListener("pointerdown", (e) => {
  const li = e.button === 0 && e.target.closest(".chat.mail:not(.saved-mail)");
  if (li) mailDrag = { li, x0: e.clientX, y0: e.clientY };
});
document.addEventListener("pointermove", (e) => {
  if (!mailDrag) return;
  if (!mailDrag.ghost) {
    if (Math.hypot(e.clientX - mailDrag.x0, e.clientY - mailDrag.y0) < 8) return;
    const g = el("div", "mail-ghost", mailDrag.li.row.subject);
    document.body.appendChild(g);
    mailDrag.ghost = g;
    mailDrag.li.classList.add("lifted");
    document.body.classList.add("sorting");
  }
  mailDrag.ghost.style.transform = `translate(${e.clientX + 12}px, ${e.clientY + 8}px)`;
  const under = document.elementFromPoint(e.clientX, e.clientY)?.closest('#mail-list > .sec[data-sec^="mail:"]:not([data-sec="mail:saved"])');
  const ok = under && under.dataset.sec !== "mail:" + mailDrag.li.folder ? under : null;
  if (mailDrag.over !== ok) {
    mailDrag.over?.classList.remove("drop-on");
    ok?.classList.add("drop-on");
    mailDrag.over = ok;
  }
});
document.addEventListener("pointerup", () => {
  if (!mailDrag) return;
  const { li, ghost, over } = mailDrag;
  mailDrag = null;
  if (!ghost) return;
  ghost.remove();
  li.classList.remove("lifted");
  over?.classList.remove("drop-on");
  document.body.classList.remove("sorting");
  addEventListener("click", (e) => e.stopPropagation(), { capture: true, once: true });
  if (over) mailDo(li.row, li.folder, "move", over.dataset.sec.slice(5));
});

async function loadFolders() {
  try {
    mailbox.folders = await invoke("mail_folders");
    mailbox.errors.delete("folders");
    loadMailSaved();
  } catch (e) {
    mailbox.errors.set("folders", String(e));
    console.warn("mail folders", e);
  }
  drawChats();
}

// A folder's threads: the page shown, from the disk cache at once (Rust's
// mail_threads), then what changed in Outlook since (mail_sync), the page
// read again from the cache when something did.
async function readThreads(folder) {
  const n = mailbox.shown.get(folder) || MAIL_SHOWN;
  const rows = await invoke("mail_threads", { folder, top: n + 1, skip: 0 });
  const p = mailbox.paged.get(folder) || { done: false, busy: false };
  p.more = rows.length > n;
  mailbox.paged.set(folder, p);
  mailbox.threads.set(folder, rows.slice(0, n));
  mailbox.errors.delete(folder);
}

function loadThreads(folder) {
  if (mailbox.threads.get(folder) instanceof Promise) return mailbox.threads.get(folder);
  const first = !Array.isArray(mailbox.threads.get(folder));
  const p = readThreads(folder)
    .catch((e) => {
      if (first) mailbox.threads.delete(folder);
      mailbox.errors.set(folder, String(e));
    })
    .then(() => {
      drawChats();
      syncMail(folder);
    });
  if (first) mailbox.threads.set(folder, p);
  return p;
}

// what changed in Outlook into the cache, a few pages a call, till done
const mailSyncing = new Set();
async function syncMail(folder) {
  if (!LIVE || mailSyncing.has(folder)) return;
  mailSyncing.add(folder);
  try {
    for (let i = 0; i < 200; i++) {
      const s = await invoke("mail_sync", { folder });
      if (s.changed) {
        await readThreads(folder);
        drawChats();
      }
      if (s.done) {
        const p = mailbox.paged.get(folder);
        if (p) p.done = true;
        break;
      }
    }
  } catch (e) {
    // nothing read yet: say why; otherwise the cache's page stays
    if (!(mailbox.threads.get(folder) || []).length) {
      mailbox.errors.set(folder, String(e));
      drawChats();
    } else console.warn("mail sync", folder, e);
  } finally {
    mailSyncing.delete(folder);
  }
}

// "Show more": the next page, from the cache
async function moreThreads(folder) {
  mailbox.shown.set(folder, (mailbox.shown.get(folder) || MAIL_SHOWN) + MAIL_SHOWN);
  await readThreads(folder).catch((e) => toast(t("Could not read this folder: {0}", [String(e)])));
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
function mailToLine(m) {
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
  for (const li of $("mail-list").querySelectorAll(".chat.mail")) li.classList.toggle("on", li.row.conversation === c);
}

async function openThread(r, folder) {
  closeResults();
  closePanel();
  if (!sideOpening) closeSide();
  // the chat that was open steps aside (its draft kept)
  if (current) {
    if (schedAt) clearSched();
    stashDraft(current);
    current = null;
    for (const li of $("chats").querySelectorAll(".chat.on")) li.classList.remove("on");
  }
  if (mailbox.open) stashMail();
  mailbox.open = { row: r, folder, got: null };
  markMailRows();
  composerToMail(true);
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
  mailbox.open.got = got;
  drawThread(got);
  loadMailFrames();
  const n = mailCast(got).reduce((k, [, list]) => k + list.length, 0);
  $("mail-people").hidden = !n;
  $("mail-people-n").textContent = n || "";
  restoreMail();
  // read now, here and in Outlook
  if (r.unread) {
    const f = (mailbox.folders || []).find((x) => x.id === folder);
    if (f) f.unread = Math.max(0, f.unread - r.unread);
    r.unread = 0;
    drawChats();
  }
}

// who an e-mail is with, as its latest message has them: who sent it, and
// its To, Cc and Bcc (Bcc only on what you sent), each once
function mailCast(got) {
  const last = [...got].reverse().find((m) => !m.quoted) || got[got.length - 1];
  if (!last) return [];
  const seen = new Set();
  const once = (list) => list.filter((p) => {
    const k = (p.email || p.name).toLowerCase();
    if (!k || seen.has(k)) return false;
    seen.add(k);
    return true;
  });
  return [
    [t("From"), once([{ name: last.sender, email: last.email }])],
    [t("To"), once(last.to_addr || [])],
    ["Cc", once(last.cc_addr || [])],
    [t("Bcc"), once(last.bcc_addr || [])],
  ].filter(([, list]) => list.length);
}

// the header's people button: as a chat's, a popover with each section
// ("To (2)"), each person with photo and presence; a click opens their card
$("mail-people").addEventListener("click", async (e) => {
  const got = mailbox.open && mailbox.open.got;
  if (!got) return;
  const anchor = e.currentTarget;
  closeMenu();
  const pop = el("div", "menu people-pop mail-people");
  pop.id = "menu";
  const cast = mailCast(got);
  const rows = new Map();
  for (const [label, list] of cast) {
    pop.appendChild(el("div", "pp-h", `${label} (${list.length})`));
    for (const p of list) {
      const row = el("button", "mi pp-row");
      const av = avatar(p.name || p.email, "one", null, p.email);
      const txt = el("span", "lbl");
      txt.appendChild(el("span", "pp-name", p.name || p.email));
      if (p.email && p.name) txt.appendChild(el("span", "detail pp-mail", p.email));
      row.append(av, txt);
      row.title = p.email || p.name;
      row.addEventListener("click", () => {
        closeMenu();
        const mri = row.dataset.mri;
        if (mri) profileCard(mri);
        else if (p.email) copy(p.email);
      });
      if (p.email) rows.set(p.email.toLowerCase(), [...(rows.get(p.email.toLowerCase()) || []), [row, av]]);
      pop.appendChild(row);
    }
  }
  document.body.appendChild(pop);
  const r = anchor.getBoundingClientRect();
  pop.style.left = Math.max(8, Math.min(r.right - pop.offsetWidth, innerWidth - pop.offsetWidth - 8)) + "px";
  pop.style.top = r.bottom + 4 + "px";
  // who of them is in Teams: their presence, and their card on a click
  if (!LIVE || !rows.size) return;
  const mris = await invoke("mris_by_email", { emails: [...rows.keys()] }).catch(() => ({}));
  const pres = await invoke("presence", { mris: Object.values(mris) }).catch(() => ({}));
  for (const [email, mri] of Object.entries(mris)) for (const [row, av] of rows.get(email) || []) {
    row.dataset.mri = mri;
    row.title = t("Open their card");
    if (mri === window.__TTUYRMSH_ME__) row.querySelector(".pp-mail")?.replaceWith(el("span", "detail", t("You")));
    if (pres[mri]) av.appendChild(badge(pres[mri]));
  }
});

// a chat, the search or a panel takes the place of the open thread
function closeMail() {
  if (!mailbox.open) return;
  stashMail();
  setContext(null);
  composerToMail(false);
  mailbox.open = null;
  $("mailconv").hidden = true;
  $("empty").hidden = false;
  markMailRows();
}

// a meeting's days and hours: "Thu, Jan 7 · 3:00 PM – 4:00 PM"; whole days
// without hours (their end is the midnight after the last)
function meetingWhen(from, to, allDay) {
  const a = new Date(from), b = new Date(allDay ? to - 1 : to);
  const day = (d) => dateText(d, { weekday: "short", day: "numeric", month: "short", year: d.getFullYear() === new Date().getFullYear() ? undefined : "numeric" });
  if (allDay) return (sameDay(a, b) ? day(a) : `${day(a)} – ${day(b)}`) + " · " + t("All day");
  return sameDay(a, b) ? `${day(a)} · ${hm(from)} – ${hm(to)}` : `${day(a)}, ${hm(from)} – ${day(b)}, ${hm(to)}`;
}

// midnight to midnight here
const wholeDays = ([from, to]) => to > from && [from, to].every((ms) => new Date(ms).getHours() + new Date(ms).getMinutes() === 0);

// a meeting's e-mail, atop its words: what it is, when, where, and what
// it changed (the old value beside the new)
function meetingCard(m) {
  const x = m.meeting;
  const who = m.sender || m.email;
  const answers = m.mine
    ? { accepted: t("You accepted the meeting"), tentative: t("You may attend the meeting"), declined: t("You declined the meeting") }
    : { accepted: t("{0} accepted the meeting", [who]), tentative: t("{0} may attend the meeting", [who]), declined: t("{0} declined the meeting", [who]) };
  const card = el("div", "meet-card " + x.kind + (x.outdated ? " outdated" : ""));
  const head = el("div", "meet-kind");
  head.append(icon("calendar-blank"), el("span", null, answers[x.kind] || { update: t("Meeting updated"), cancelled: t("Meeting cancelled") }[x.kind] || t("Meeting invitation")));
  if (x.outdated) {
    const old = el("span", "meet-old", t("Out of date"));
    old.title = t("A later e-mail changed or cancelled this meeting");
    head.appendChild(old);
  }
  card.append(head, el("div", "meet-title", m.subject));
  const line = (cls, name, text, was) => {
    const row = el("div", "meet-line " + cls);
    const what = el("div");
    what.appendChild(el("div", "meet-now", text));
    if (was != null) what.appendChild(el("div", "meet-was", t("Before: {0}", [was])));
    row.append(icon(name), what);
    card.appendChild(row);
  };
  const long = x.all_day ? "" : ` (${span(x.end_ms - x.start_ms)})`;
  line("when" + (x.before ? " changed" : ""), "clock", meetingWhen(x.start_ms, x.end_ms, x.all_day) + long, x.before ? meetingWhen(...x.before, wholeDays(x.before)) : null);
  if (x.proposed) line("changed", "clock", t("Proposes: {0}", [meetingWhen(...x.proposed, wholeDays(x.proposed))]));
  if (x.location || x.before_location) line(x.before_location != null ? "changed" : "", "map-pin", x.location || t("No place"), x.before_location != null ? x.before_location || t("No place") : null);
  if (x.series || x.occurrence) line("", "arrows-clockwise", x.series ? t("Recurring series; the first is on this date") : t("One meeting of a series"));
  if (x.text_changed) line("", "note-pencil", t("The description changed"));
  return card;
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
    // a quoted one's headers name people their own way: not counted
    if (!m.quoted) {
      if (!people) {
        const to = mailToLine(m);
        if (to) frag.appendChild(mailLine(to, "users-three"));
      } else {
        const came = [...now].filter((p) => !people.has(p)), left = [...people].filter((p) => !now.has(p));
        if (came.length) frag.appendChild(mailLine(t("{0} came into the e-mail", [came.join(", ")]), "users-three"));
        if (left.length) frag.appendChild(mailLine(t("{0} left the e-mail", [left.join(", ")]), "users-three"));
      }
      people = now;
    }
    // nothing written (an answer to an invitation: "Aceito: Daily"): a line
    const empty = !/<img|\S/.test((m.html || "").replace(/<(?!img)[^>]*>|&nbsp;/g, ""));
    if (empty && !m.meeting) {
      frag.appendChild(mailLine(`${m.sender} · ${m.subject}`, "calendar-blank"));
      continue;
    }
    // saved (flagged) and reminded, marked as a chat message's
    if (m.flagged) savedIds.add("mail:" + m.id);
    else savedIds.delete("mail:" + m.id);
    if (m.reminder_ms && m.reminder_ms > Date.now()) remindIds.add("mail:" + m.id);
    else remindIds.delete("mail:" + m.id);
    const first = !last || last.email !== m.email || m.ms - last.ms > 10 * 60e3;
    const row = drawMessage({ id: "mail:" + m.id, mine: m.mine, sender: m.sender, sender_mri: m.email, ms: m.ms, html: m.html || "<p></p>", reactions: m.reactions || [], files: mailFiles(m), links: [], mail: m }, first);
    row.classList.add("mail");
    // beside its time: its sensitivity label and its importance, as tags
    const meta = row.querySelector(".meta");
    if (meta && m.important) {
      const tag = el("span", "mail-tag important", t("Important"));
      tag.prepend(icon("warning-circle"));
      meta.appendChild(tag);
    }
    if (meta && m.label) {
      const tag = el("span", "mail-tag", m.label);
      tag.prepend(icon("shield-check"));
      tag.title = t("Sensitivity label");
      meta.appendChild(tag);
    }
    applyStyles(row.querySelector(".body"));
    if (!m.designed) foldSignature(row.querySelector(".body"));
    // laid out by its sender: on paper, as sent (mail.rs `designed`)
    if (m.designed) {
      row.querySelector(".bubble")?.classList.add("paper");
      if (document.documentElement.dataset.theme === "dark") requestAnimationFrame(() => darkMail(row.querySelector(".body")));
    }
    if (m.meeting) {
      const body = row.querySelector(".body");
      body.before(meetingCard(m));
      body.hidden = empty;
    }
    // only in another's history (from before you were in it, or sent elsewhere)
    if (m.quoted) {
      row.classList.add("quoted");
      row.querySelector(".meta")?.appendChild(el("span", "hist", t("from the history")));
    }
    // a quoted one is no message in your mailbox: its bar has only what
    // needs no message of Outlook's (Claude, its text)
    const wrap = el("div", "item");
    wrap.mailRow = m;
    wrap.appendChild(row);
    frag.appendChild(wrap);
    last = m;
  }
  const box = $("mail-msgs");
  box.replaceChildren(frag);
  decorateMailFrames();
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
    for (const f of folders) if (mailbox.threads.has(f)) syncMail(f);
    if (mailbox.open && n.conversation === mailbox.open.row.conversation) {
      reloadThread();
    }
  }, 1500);
}

// without Outlook's channel: the open folder again every minute
let mailPushed = false;
setInterval(() => {
  if (!LIVE || mailPushed || !document.hasFocus()) return;
  for (const s of mailSections()) if (isOpenSec(s.key, !!s.inbox)) syncMail(s.key.slice(5));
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

function reloadThread() {
  const o = mailbox.open;
  if (!o) return;
  invoke("mail_thread", { conversation: o.row.conversation })
    .then((got) => {
      if (mailbox.open !== o) return;
      o.got = got;
      drawThread(got);
    })
    .catch(() => {});
}

// the files sent with a message, drawn as a chat's: a picture in place, a
// card for the rest; a click saves it to Downloads and opens it (a cloud
// file opens as a chat's)
function mailFiles(m) {
  return (m.files || []).map((f) => ({ ...f, open: f.id ? () => openMailFile(f) : null }));
}
function openMailFile(f) {
  toast(t("Downloading {0}…", { 0: f.name }));
  invoke("mail_file", { id: f.id }).then(
    (path) => toast(t("Saved to {0}", { 0: path })),
    (e) => toast(t("Couldn't open it: {0}", { 0: e })),
  );
}

// ---- one e-mail's own actions, as a chat message's ------------------------
// (docs/mail-actions.md) The same bar on hover and the same ⋯ menu, in the
// same order and words; what only e-mail has, in its place in the menu.

// a message only in another's history (quoted, or a part of one): not in
// your mailbox, so nothing Outlook does on a message applies
const mailQuoted = (r) => r.quoted || r.id.includes("#");

// the bar: reactions, answer, answer all, forward (as Outlook's), Claude, ⋯
function mailActions(m) {
  const r = m.mail;
  const bar = el("div", "actions");
  const btn = (ic, title, run, cls = "qr") => {
    const b = el("button", cls);
    b.title = title;
    b.appendChild(icon(ic));
    b.addEventListener("click", run);
    bar.appendChild(b);
    return b;
  };
  if (mailQuoted(r)) {
    if (featureOn("claude")) btn("sparkle", t("Ask Claude about this"), () => openMailFrame(r), "qr ai");
    btn("dots-three", t("More options"), (e) => mailMessageMenu(m, e.currentTarget), "qr more");
    return bar;
  }
  // Outlook's reactions, the first four as Teams' bar has them
  for (const [key, emoji, pic] of MAIL_REACTIONS.slice(0, 4)) {
    const b = btn(null, key, () => mailReact(m, key));
    b.replaceChildren(emojiImg(pic, emoji, reactionUrl(pic)));
  }
  btn("smiley", t("More reactions"), (e) => mailReactMenu(m, e.currentTarget));
  bar.appendChild(el("span", "sep"));
  btn("arrow-bend-up-left", t("Reply"), () => answerMail(r, "one"));
  btn("arrow-bend-double-up-left", t("Reply all"), () => answerMail(r, "all"));
  btn("arrow-bend-up-right", t("Forward"), () => forwardDialog(m));
  bar.appendChild(el("span", "sep"));
  if (featureOn("claude")) btn("sparkle", t("Ask Claude about this"), () => openMailFrame(r), "qr ai");
  btn("dots-three", t("More options"), (e) => mailMessageMenu(m, e.currentTarget), "qr more");
  return bar;
}

// Outlook's six (one each): its name, the emoji, Teams' picture of it
const MAIL_REACTIONS = [["like", "👍", "like"], ["heart", "❤️", "heart"], ["laugh", "😆", "laugh"], ["surprised", "😮", "surprised"], ["sad", "😢", "sad"], ["celebrate", "🎉", "party"]];

function mailReactMenu(m, anchor) {
  const mine = (m.reactions || []).find((x) => x.mine)?.key;
  showMenu(MAIL_REACTIONS.map(([key, emoji]) => ({ label: `${emoji}  ${t(key)}${key === mine ? " ✓" : ""}`, act: () => mailReact(m, key) })), anchor);
}

// yours, in Outlook too: one, as Outlook has it (another replaces it), the
// same again takes it off
async function mailReact(m, key) {
  const before = (m.reactions || []).map((x) => ({ ...x, who: [...(x.who || [])], mris: [...(x.mris || [])] }));
  const mine = before.find((x) => x.mine)?.key;
  const set = key === mine ? "" : key;
  let list = before.map((x) => ({ ...x, who: [...x.who], mris: [...x.mris] }));
  const old = list.find((x) => x.mine);
  if (old) {
    const i = old.who.indexOf("You");
    if (i >= 0) old.who.splice(i, 1), old.mris.splice(i, 1);
    old.n -= 1;
    old.mine = false;
  }
  if (set) {
    const [, emoji, pic] = MAIL_REACTIONS.find((x) => x[0] === set);
    let x = list.find((y) => y.key === set);
    if (!x) list.push((x = { key: set, emoji, picture: reactionUrl(pic), n: 0, who: [], mris: [] }));
    x.n += 1;
    x.mine = true;
    x.who.unshift("You");
    x.mris.unshift("");
  }
  m.reactions = m.mail.reactions = list.filter((x) => x.n > 0);
  redrawMailThread();
  try {
    await invoke("mail_message_act", { id: m.mail.id, act: "react:" + set, atMs: null });
  } catch (e) {
    m.reactions = m.mail.reactions = before;
    redrawMailThread();
    toast(t("Couldn't react: {0}", { 0: e }));
  }
}

// the open thread again, where it was scrolled
function redrawMailThread() {
  const got = mailbox.open && mailbox.open.got;
  if (!got) return;
  const scroller = $("mail-msgs").closest(".messages");
  const top = scroller.scrollTop;
  drawThread(got);
  scroller.scrollTop = top;
}

// ---- Claude: frames on an e-mail ------------------------------------------------
// As a chat's (app.js): a conversation with Claude about some of the
// thread's messages, never sent, opened on a message (its bar or its ⋯), a
// frame around them pulled wider or narrower by its edges, your lines and
// Claude's under them. Kept with the chats' (frames and private lines,
// under "mail:<conversation>"), so it is there when the e-mail opens again.

let mailFrames = [];
let mailPrivates = [];
const mailFeet = new Map();    // frame id -> its foot
const mailHandles = new Map(); // frame id -> [top, bottom]

const mailFrameKey = () => mailbox.open && mailbox.open.row && mailbox.open.row.conversation ? "mail:" + mailbox.open.row.conversation : null;
const inMailFrame = (f, r) => !!r && r.ms >= f.first && r.ms <= f.last;

// the open e-mail's frames and lines, from the cache
async function loadMailFrames() {
  const key = mailFrameKey();
  mailFrames = [];
  mailPrivates = [];
  mailFeet.clear();
  mailHandles.clear();
  if (!key || !featureOn("claude")) return decorateMailFrames();
  const [fs, ps] = await Promise.all([invoke("frames", { conv: key }).catch(() => []), invoke("privates", { conv: key }).catch(() => [])]);
  if (mailFrameKey() !== key) return;
  mailFrames = fs;
  mailPrivates = ps;
  decorateMailFrames();
}

// each message's wrapper in a frame or not, its edges and its foot; the
// lines between two of a frame's messages (a day, people who came) in it too
function decorateMailFrames() {
  const box = $("mail-msgs");
  if (!box) return;
  const all = [...box.children];
  const items = all.filter((n) => n.mailRow);
  for (const n of all) {
    n.classList.remove("framed", "f-top", "f-bot");
    for (const c of [...n.children]) if (c.classList.contains("f-handle") || c.classList.contains("frame-foot")) c.remove();
  }
  items.forEach((w, i) => {
    const r = w.mailRow;
    const f = mailFrames.find((x) => inMailFrame(x, r));
    if (!f) return;
    const [top, bottom] = mailHandlesOf(f);
    w.classList.add("framed");
    if (!inMailFrame(f, items[i - 1]?.mailRow)) {
      w.classList.add("f-top");
      w.appendChild(top);
    }
    if (!inMailFrame(f, items[i + 1]?.mailRow)) {
      w.classList.add("f-bot");
      w.append(mailFootOf(f), bottom);
    }
  });
  let before = null;
  all.forEach((n, i) => {
    if (n.mailRow) return (before = n);
    const after = all.slice(i + 1).find((x) => x.mailRow);
    const f = before && after && mailFrames.find((x) => inMailFrame(x, before.mailRow) && inMailFrame(x, after.mailRow));
    if (f) n.classList.add("framed");
  });
  for (const foot of mailFeet.values()) countMailFoot(foot);
}

function mailHandlesOf(f) {
  if (!mailHandles.has(f.id)) mailHandles.set(f.id, [mailHandle(f, "top"), mailHandle(f, "bot")]);
  return mailHandles.get(f.id);
}

// an edge you drag over the messages: the frame takes in what it passes
function mailHandle(f, side) {
  const h = el("div", "f-handle " + side);
  h.title = side === "top" ? t("Drag up to take in earlier messages") : t("Drag down to take in later messages");
  h.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    const scroller = $("mail-msgs").closest(".messages");
    let y = e.clientY;
    document.body.classList.add("frame-drag");
    const pick = () => {
      const r = scroller.getBoundingClientRect();
      if (y < r.top + 40) scroller.scrollTop -= 14;
      else if (y > r.bottom - 40) scroller.scrollTop += 14;
      const items = [...$("mail-msgs").children].filter((n) => n.mailRow);
      let j = items.findIndex((n) => n.getBoundingClientRect().bottom > y);
      if (j < 0) j = items.length - 1;
      const at = items[j] && items[j].mailRow;
      if (!at) return;
      const ms = side === "top" ? Math.min(at.ms, f.last) : Math.max(at.ms, f.first);
      if (ms === (side === "top" ? f.first : f.last)) return;
      if (side === "top") f.first = ms;
      else f.last = ms;
      decorateMailFrames();
    };
    const timer = setInterval(pick, 60);
    const move = (ev) => { y = ev.clientY; pick(); };
    const up = () => {
      clearInterval(timer);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.classList.remove("frame-drag");
      invoke("frame_span", { id: f.id, first: f.first, last: f.last }).catch((err) => toast(String(err)));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  });
  return h;
}

function mailFootOf(f) {
  if (!mailFeet.has(f.id)) mailFeet.set(f.id, buildMailFoot(f));
  return mailFeet.get(f.id);
}

function buildMailFoot(f) {
  const foot = el("div", "frame-foot");
  foot.frame = f;
  const head = el("div", "ff-head");
  const close = el("button", "ff-end");
  close.title = t("End this conversation with Claude: it and its lines go");
  close.append(icon("x"), el("span", null, t("End")));
  close.addEventListener("click", () => closeMailFrame(f));
  head.append(icon("sparkle"), el("b", null, "Claude"), el("span", "ff-count"), el("span", "ff-only", t("· only you see this")), close);
  const lines = el("div", "ff-lines");
  const box = el("div", "ff-box");
  const input = el("textarea");
  input.rows = 1;
  input.placeholder = t("Ask Claude about these messages");
  const fit = () => {
    input.style.height = "auto";
    input.style.height = Math.min(input.scrollHeight, 140) + "px";
  };
  input.addEventListener("input", fit);
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      mailFrameAsk(f, foot);
    } else if (e.key === "Escape" && frameBusy.has(f.id)) invoke("frame_stop", { id: f.id });
    else if (e.key === "Escape") input.blur();
  });
  const send = el("button", "icon-btn ff-send");
  send.addEventListener("click", () => (frameBusy.has(f.id) ? invoke("frame_stop", { id: f.id }) : mailFrameAsk(f, foot)));
  box.append(input, send);
  foot.append(head, lines, box);
  fillMailFoot(foot);
  return foot;
}

function countMailFoot(foot) {
  const got = (mailbox.open && mailbox.open.got) || [];
  const n = got.filter((r) => inMailFrame(foot.frame, r)).length;
  foot.querySelector(".ff-count").textContent = n === 1 ? t("about 1 message") : t("about {0} messages", { 0: n });
}

// a draft of Claude's goes to the box as an answer to all, on the newest
// message of the frame that is in your mailbox
const mailLineOpts = {
  use: (p) => {
    const got = (mailbox.open && mailbox.open.got) || [];
    const f = mailFrames.find((x) => x.id === p.frame);
    const to = [...got].reverse().find((r) => !mailQuoted(r) && (!f || inMailFrame(f, r))) || [...got].reverse().find((r) => !mailQuoted(r));
    if (to) answerMail(to, "all");
    setEditor(p.html);
    compose.focus();
  },
  reload: async () => {
    const key = mailFrameKey();
    if (!key) return;
    mailPrivates = await invoke("privates", { conv: key }).catch(() => []);
    for (const foot of mailFeet.values()) fillMailFoot(foot);
  },
};

function fillMailFoot(foot) {
  const f = foot.frame;
  const mine = mailPrivates.filter((p) => p.frame === f.id);
  const lines = foot.querySelector(".ff-lines");
  lines.replaceChildren(...mine.map((p) => frameLine(p, mailLineOpts)));
  if (!mine.length && !frameBusy.has(f.id)) lines.appendChild(el("div", "ff-hint", t("Drag the frame's edges to take in the messages Claude should look at, then ask.")));
  if (frameBusy.has(f.id)) {
    const wait = el("div", "fl by-claude wait");
    wait.append(sparkleAvatar(), el("div", "fw"));
    drawWork(wait, f.id);
    lines.appendChild(wait);
  }
  const send = foot.querySelector(".ff-send");
  const busy = frameBusy.has(f.id);
  send.classList.toggle("stop", busy);
  send.title = busy ? t("Stop Claude") : t("Ask Claude (Enter)");
  send.replaceChildren(icon(busy ? "stop" : "paper-plane-right"));
  countMailFoot(foot);
}

// a new frame around message `r` alone (you pull it wider), or the box of
// the one it is already in
async function openMailFrame(r) {
  const key = mailFrameKey();
  if (!key || !r) return;
  const had = mailFrames.find((x) => inMailFrame(x, r));
  if (had) return mailFootOf(had).querySelector("textarea").focus();
  try {
    const f = await invoke("frame_open", { conv: key, msg: r.ms });
    if (mailFrameKey() !== key) return;
    mailFrames.push(f);
    decorateMailFrames();
    const foot = mailFootOf(f);
    foot.scrollIntoView({ block: "nearest" });
    foot.querySelector("textarea").focus();
  } catch (e) {
    toast(`✦ ${e}`);
  }
}

function closeMailFrame(f) {
  const go = async () => {
    await invoke("frame_close", { id: f.id }).catch((e) => toast(String(e)));
    mailFrames = mailFrames.filter((x) => x !== f);
    mailFeet.delete(f.id);
    mailHandles.delete(f.id);
    mailPrivates = mailPrivates.filter((p) => p.frame !== f.id);
    decorateMailFrames();
  };
  if (!mailPrivates.some((p) => p.frame === f.id)) return go();
  confirmDialog(t("End this conversation with Claude? Its lines go with it."), t("End"), go);
}

// the framed messages as Claude reads them: "[time] Name: text"
function mailTranscript(f) {
  const got = (mailbox.open && mailbox.open.got) || [];
  return got
    .filter((r) => inMailFrame(f, r))
    .map((r) => {
      const d = new Date(r.ms);
      const when = `${String(d.getDate()).padStart(2, "0")}/${String(d.getMonth() + 1).padStart(2, "0")} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
      const who = r.email ? `${r.sender} <${r.email}>` : r.sender;
      return `[${when}] ${who}: ${textOf({ html: r.html })}`;
    })
    .join("\n");
}

async function mailFrameAsk(f, foot) {
  const input = foot.querySelector("textarea");
  const text = input.value.trim();
  const key = mailFrameKey();
  if (!text || !key) return;
  if (frameBusy.has(f.id)) return toast(t("✦ Claude is still answering"));
  let said;
  try {
    said = await invoke("frame_say", { id: f.id, text });
  } catch (e) {
    return toast(`✦ ${e}`);
  }
  input.value = "";
  input.style.height = "auto";
  if (said.kind === "dir") return toast(t("✦ This chat's conversations with Claude run in {0}", { 0: said.note }));
  if (said.kind === "dirall") return toast(t("✦ Talkbacks without a folder of their own run in {0}", { 0: said.note }));
  if (said.kind === "new") return toast(t("✦ The next question starts a new conversation with Claude"));
  const subject = (mailbox.open && mailbox.open.row.subject) || "";
  frameBusy.add(f.id);
  frameWork.set(f.id, { start: Date.now(), steps: [] });
  mailPrivates.push(said.row);
  fillMailFoot(foot);
  const watch = setInterval(async () => {
    const steps = await invoke("frame_progress", { id: f.id }).catch(() => null);
    const w = frameWork.get(f.id);
    if (!w || !frameBusy.has(f.id)) return;
    if (steps) w.steps = steps;
    const wait = mailFeet.get(f.id)?.querySelector(".fl.wait");
    if (wait) drawWork(wait, f.id);
  }, 700);
  try {
    const rows = await invoke("mail_frame_answer", { id: f.id, text, transcript: mailTranscript(f), subject });
    if (mailFrameKey() === key) mailPrivates = rows || [];
    else toast(t("✦ Claude answered about {0}", { 0: subject }));
  } catch (e) {
    toast(String(e) === "stopped" ? t("✦ Claude stopped") : `✦ ${e}`);
  }
  clearInterval(watch);
  frameBusy.delete(f.id);
  frameWork.delete(f.id);
  if (mailFrameKey() === key) fillMailFoot(foot);
}

// Outlook's "Ignore": this conversation and what comes to it later go to
// Deleted Items, in Outlook too
function ignoreMail(r) {
  confirmDialog(t("Ignore this conversation? It and whatever comes to it later go to Deleted Items."), t("Ignore"), async () => {
    try {
      await invoke("mail_ignore", { conversation: r.conversation, on: true });
    } catch (e) {
      return toast(t("Couldn't: {0}", { 0: e }));
    }
    toast(t("Ignored: it goes to Deleted Items"));
    const folder = mailbox.open && mailbox.open.folder;
    closeMail();
    if (folder) syncMail(folder);
  });
}

// the box answers this message (not the newest), "Replying to …" on top
function answerMail(r, how) {
  if (!mailbox.open) return;
  mailTo = { ...mailTo, how, target: r.id, ...mailPeopleFor(how, r) };
  drawMailTo();
  setContext("reply", { sender: r.sender, html: r.html });
  if (how === "forward") $("mail-to").querySelector("input")?.focus();
}

function mailMessageMenu(m, anchor) {
  const r = m.mail;
  const id = "mail:" + r.id;
  const saved = savedIds.has(id);
  if (mailQuoted(r)) return showMenu([
    featureOn("claude") && { icon: "sparkle", label: t("Ask Claude about this"), act: () => openMailFrame(r) },
    { icon: "file", label: t("Copy text"), act: () => copy(textOf(m)) },
  ].filter(Boolean), anchor);
  const items = [
    { icon: "arrow-bend-up-left", label: t("Reply"), act: () => answerMail(r, "one") },
    { icon: "arrow-bend-double-up-left", label: t("Reply all"), act: () => answerMail(r, "all") },
    { icon: "arrow-bend-up-right", label: t("Forward"), hint: "F", act: () => forwardDialog(m) },
    r.link && { icon: "link-simple", label: t("Copy link"), act: () => copy(r.link) },
    { icon: saved ? "bookmark-simple-fill" : "bookmark-simple", label: saved ? t("Remove from saved") : t("Save this message"), hint: "S", act: () => mailMark(m, saved ? "unflag" : "flag") },
    { icon: "alarm", label: t("Remind me"), sub: () => remindTimes((ms) => mailMark(m, "remind", ms)) },
    { icon: "trash", label: t("Delete"), hint: "Del", act: () => confirmDialog(t("Delete this message?"), t("Delete"), () => mailMark(m, "delete")) },
    "-",
    { icon: "eye-slash", label: t("Mark as unread"), hint: "U", act: () => mailMark(m, "unread") },
    "-",
    !r.mine && { icon: "chat-circle-text", label: t("Chat with {0}", { 0: r.sender.split(" ")[0] }), act: () => chatAbout(r, false) },
    { icon: "users-three", label: t("Chat with everyone"), act: () => chatAbout(r, true) },
    { icon: "video-camera", label: t("Meeting with everyone"), act: () => meetAbout(r) },
    "-",
    featureOn("claude") && { icon: "sparkle", label: t("Ask Claude about this"), act: () => openMailFrame(r) },
    r.conversation && { icon: "bell-slash", label: t("Ignore conversation"), act: () => ignoreMail(r) },
    "-",
    { icon: "info", label: t("Message details"), act: () => mailDetails(r) },
    { icon: "download-simple", label: t("Save as file (.eml)"), act: () => saveEml(r) },
    { icon: "printer", label: t("Print"), act: () => printMail() },
    "-",
    { label: t("More actions"), sub: () => [
      { icon: "file", label: t("Copy text"), act: () => copy(textOf(m)) },
    ] },
  ];
  showMenu(items.filter(Boolean), anchor);
}

// Outlook's "View ▸ Message details": the headers, the route it took
function mailDetails(r) {
  modal(t("Message details"), async (card, close) => {
    card.classList.add("mail-details");
    const box = el("pre", "mail-headers", t("Loading…"));
    card.appendChild(box);
    const row = el("div", "btns");
    const cp = el("button", "btn", t("Copy"));
    const ok = el("button", "btn primary", t("Close"));
    ok.addEventListener("click", close);
    row.append(cp, ok);
    card.appendChild(row);
    try {
      const h = await invoke("mail_headers", { id: r.id });
      const text = h.map(([n, v]) => `${n}: ${v}`).join("\n");
      box.textContent = text || t("Outlook sent none.");
      cp.addEventListener("click", () => copy(text));
    } catch (e) {
      box.textContent = String(e);
    }
  });
}

// Outlook's "Download ▸ as .eml": to the downloads folder
async function saveEml(r) {
  try {
    const path = await invoke("mail_save_eml", { id: r.id, subject: r.subject || "" });
    toast(t("Saved in {0}", { 0: path }));
  } catch (e) {
    toast(t("Couldn't save: {0}", { 0: e }));
  }
}

// the open thread, laid out for paper: only the messages (style.css @media print)
function printMail() {
  const sheet = el("div");
  sheet.id = "print-sheet";
  sheet.append(el("h1", null, $("mail-title").textContent), $("mail-msgs").cloneNode(true));
  sheet.querySelector("#mail-msgs").removeAttribute("id");
  document.body.appendChild(sheet);
  document.body.classList.add("printing-mail");
  const done = () => (document.body.classList.remove("printing-mail"), sheet.remove());
  addEventListener("afterprint", done, { once: true });
  window.print();
  setTimeout(done, 60e3);
}

// save, remind, delete, unread: this message, in Outlook too
async function mailMark(m, act, atMs) {
  const r = m.mail;
  const id = "mail:" + r.id;
  const said = { flag: t("Saved 🔖"), unflag: t("Removed from saved"), unread: t("Marked as unread"), delete: t("Deleted") }[act]
    || t("I'll remind you {0}", { 0: dateText(new Date(atMs), { weekday: "short", hour: HOUR, minute: "2-digit" }) });
  try {
    await invoke("mail_message_act", { id: r.id, act, atMs: atMs || null });
  } catch (e) {
    return toast(t("Couldn't save: {0}", { 0: e }));
  }
  toast(said);
  if (act === "flag" || act === "remind") (r.flagged = true), savedIds.add(id);
  if (act === "unflag") (r.flagged = false), (r.reminder_ms = null), savedIds.delete(id), remindIds.delete(id);
  if (act === "remind") (r.reminder_ms = atMs), remindIds.add(id);
  // the thread again (its marks, or without it), where it was scrolled
  const got = mailbox.open && mailbox.open.got;
  if (got && got.includes(r)) {
    if (act === "delete") got.splice(got.indexOf(r), 1);
    const scroller = $("mail-msgs").closest(".messages");
    const top = scroller.scrollTop;
    drawThread(got);
    scroller.scrollTop = top;
  }
  if (act === "unread" && mailbox.open) {
    mailbox.open.row.unread = (mailbox.open.row.unread || 0) + 1;
    drawChats();
  }
  quickRows();
  if (["flag", "unflag", "remind"].includes(act)) loadMailSaved();
  if (mailbox.open && mailbox.open.folder) syncMail(mailbox.open.folder);
}

// Teams people of an e-mail: its sender, or everyone in it but you
async function chatAbout(r, all) {
  const people = all ? [{ name: r.sender, email: r.email }, ...(r.to_addr || []), ...(r.cc_addr || [])] : [{ name: r.sender, email: r.email }];
  const emails = [...new Set(people.map((p) => (p.email || "").toLowerCase()).filter(Boolean))];
  const mris = await invoke("mris_by_email", { emails }).catch(() => ({}));
  const me = window.__TTUYRMSH_ME__;
  const found = emails.filter((e) => mris[e] && mris[e] !== me).map((e) => ({ mri: mris[e], name: people.find((p) => (p.email || "").toLowerCase() === e)?.name || e }));
  const outside = emails.filter((e) => !mris[e]);
  if (!found.length) return toast(t("No one here is in Teams"));
  if (outside.length) toast(t("Not in Teams: {0}", { 0: outside.join(", ") }));
  if (found.length === 1) {
    const [cid, title] = await invoke("chat_with", { mri: found[0].mri });
    return openById(cid, title, "one");
  }
  newChat(found);
}

// a Teams meeting with everyone in it: the agenda's new meeting, filled in
function meetAbout(r) {
  const people = [{ name: r.sender, email: r.email }, ...(r.to_addr || []), ...(r.cc_addr || [])];
  const seen = new Set();
  const list = people.filter((p) => p.email && notMe(p) && !seen.has(p.email.toLowerCase()) && seen.add(p.email.toLowerCase()));
  newMeeting(list, r.subject.replace(/^((re|res|fw|fwd|enc|rv)\s*:\s*)+/i, ""));
}

// ---- answering: our message box, with To, Cc and Bcc ----------------------
// The chat's box moves under the open thread, with the people's lines on
// top; each thread keeps its draft (words, people, files) while the app runs.

const mailDrafts = new Map(); // conversation → {html, attachments, how, to, cc, bcc, shown}
let mailTo = null; // the open thread's: {how, to, cc, bcc, shown: Set("cc", "bcc")}

// the box growing (people's lines, more text) keeps the thread's end in sight
{
  const scroller = $("mail-msgs").closest(".messages");
  let atEnd = true;
  scroller.addEventListener("scroll", () => (atEnd = scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 24), { passive: true });
  new ResizeObserver(() => {
    if (mailbox.open && atEnd) scroller.scrollTop = scroller.scrollHeight;
  }).observe(document.querySelector(".composer"));
}

// the chat's message box goes under the thread, and back
function composerToMail(on) {
  const box = document.querySelector(".composer");
  if (on) {
    if (!box.closest("#mailconv")) {
      if (current) stashDraft(current);
      $("mailconv").appendChild(box);
    }
    document.body.classList.add("mail-open");
  } else if (box.closest("#mailconv")) {
    $("conv").appendChild(box);
    document.body.classList.remove("mail-open");
    $("mail-to")?.remove();
    $("mail-sign")?.remove();
    setEditor("");
    attachments = [];
    drawAttachments();
  }
}

// the one answered or forwarded: the one picked ("Replying to …"), else the
// newest you hold
const mailTarget = (got) =>
  (mailTo && mailTo.target && (got || []).find((m) => m.id === mailTo.target)) || [...(got || [])].reverse().find((m) => !m.quoted && !m.id.includes("#"));
const sameMail = (a, b) => a.email.toLowerCase() === b.email.toLowerCase();
const notMe = (p) => !ME_MAIL || p.email.toLowerCase() !== ME_MAIL;
let ME_MAIL = "";

// who an answer goes to, as Outlook: all of them, or the sender (when it
// was yours, those you wrote to); a forward, to no one yet
function mailPeopleFor(how, m) {
  if (!m || how === "forward") return { to: [], cc: [] };
  if (m.mine) ME_MAIL = m.email.toLowerCase();
  const from = { name: m.sender, email: m.email };
  const uniq = (l) => l.filter((p, i) => p.email && l.findIndex((q) => sameMail(p, q)) === i);
  if (m.mine) return how === "one" ? { to: uniq(m.to_addr), cc: [] } : { to: uniq(m.to_addr), cc: uniq(m.cc_addr) };
  if (how === "one") return { to: [from], cc: [] };
  const to = uniq([from, ...m.to_addr]).filter(notMe);
  return { to, cc: uniq(m.cc_addr).filter((p) => notMe(p) && !to.some((q) => sameMail(p, q))) };
}

function stashMail() {
  const o = mailbox.open;
  if (!o || !mailTo) return;
  if (o.fresh && isEmpty() && !attachments.length && !mailTo.to.length && !(mailTo.subject || "").trim()) return void mailDrafts.delete(o.row.conversation);
  mailDrafts.set(o.row.conversation, { html: compose.innerHTML, attachments, ...mailTo });
}

function restoreMail() {
  const o = mailbox.open;
  const d = mailDrafts.get(o.row.conversation);
  for (const m of o.got || []) if (m.mine) ME_MAIL = m.email.toLowerCase();
  if (d) {
    mailTo = { how: d.how, target: d.target || null, to: d.to, cc: d.cc, bcc: d.bcc, shown: d.shown };
    setEditor(d.html);
    attachments = d.attachments;
  } else {
    mailTo = null;
    mailTo = { how: "all", ...mailPeopleFor("all", mailTarget(o.got)), bcc: [], shown: new Set() };
    setEditor("");
    attachments = [];
  }
  // the message this draft answers, when one was picked
  const picked = mailTo.target && (o.got || []).find((m) => m.id === mailTo.target);
  setContext(picked ? "reply" : null, picked ? { sender: picked.sender, html: picked.html } : undefined);
  drawAttachments();
  drawMailTo();
  const scroller = $("mail-msgs").closest(".messages");
  scroller.scrollTop = scroller.scrollHeight;
}

const MAIL_HOW = { all: ["arrow-bend-double-up-left", "Reply all"], one: ["arrow-bend-up-left", "Reply"], forward: ["arrow-bend-up-right", "Forward"] };

function drawMailTo() {
  let box = $("mail-to");
  if (!box) {
    box = el("div", "mail-to");
    box.id = "mail-to";
    document.querySelector(".composer .box").prepend(box);
  }
  drawSignature(mailTo.how === "new");
  // closed (no formatting bar), an answer goes as Outlook's default would:
  // to all, signed; who and the signature show with the bar open. A new
  // e-mail shows its lines always: without them it goes nowhere.
  box.classList.toggle("new", mailTo.how === "new");
  if (mailTo.how === "new") return drawNewTo(box);
  const how = el("button", "mail-how");
  how.append(icon(MAIL_HOW[mailTo.how][0]), el("span", null, t(MAIL_HOW[mailTo.how][1])), icon("caret-down"));
  how.addEventListener("click", () => showMenu(Object.entries(MAIL_HOW).map(([k, [ic, label]]) => ({
    icon: ic,
    label: t(label),
    act: () => {
      mailTo = { ...mailTo, how: k, ...mailPeopleFor(k, mailTarget(mailbox.open.got)) };
      if (mailTo.target) setContext("reply", { sender: mailTarget(mailbox.open.got).sender, html: mailTarget(mailbox.open.got).html });
      drawMailTo();
      if (k === "forward") $("mail-to").querySelector("input").focus();
    },
  })), how));
  const lines = [mailLineOf("to", t("To"))];
  for (const k of ["cc", "bcc"]) if (mailTo[k].length || mailTo.shown.has(k)) lines.push(mailLineOf(k, k === "cc" ? "Cc" : t("Bcc")));
  const more = el("span", "mail-more");
  for (const k of ["cc", "bcc"]) {
    if (mailTo[k].length || mailTo.shown.has(k)) continue;
    const b = el("button", "mail-add", k === "cc" ? "Cc" : t("Bcc"));
    b.addEventListener("click", () => {
      mailTo.shown.add(k);
      drawMailTo();
      $("mail-to").querySelector(`[data-k="${k}"] input`).focus();
    });
    more.appendChild(b);
  }
  lines[0].appendChild(more);
  box.replaceChildren(how, ...lines);
}

// your Outlook signature under what you write, as Outlook shows it: what
// sending puts there (mail_send). Shown, not edited here: Outlook's to change.
const mailSigns = {};
async function drawSignature(isNew) {
  const key = isNew ? "new" : "reply";
  if (!LIVE) return;
  if (!(key in mailSigns)) mailSigns[key] = invoke("mail_signature", { new: isNew }).catch(() => null);
  const sig = await mailSigns[key];
  // the box may have moved on meanwhile (closed, another kind)
  if (!document.querySelector("#mailconv .composer") || !mailTo || (mailTo.how === "new") !== isNew) return;
  $("mail-sign")?.remove();
  if (!sig || !sig.html) return;
  const box = el("div", "mail-sign");
  box.id = "mail-sign";
  box.title = t("Your Outlook signature: it goes under your words");
  box.innerHTML = sig.html; // cleaned in Rust (ammonia)
  applyStyles(box);
  compose.after(box);
}

// An e-mail's own styles (mail.rs keeps the safe ones): the window's CSP
// (style-src 'self') ignores style="" written in HTML, so set through the
// CSSOM, which it allows. The app's own policy stays as strict.
function applyStyles(root) {
  for (const n of root.querySelectorAll("[style]")) n.style.cssText = n.getAttribute("style");
}

// In the dark theme an e-mail laid out by its sender turns dark as
// Outlook turns it: its light backgrounds go dark and its dark words go
// light, each keeping its hue; colored ones (buttons, bands) and pictures
// stay as they are.
function darkMail(root) {
  const hsl = (c) => {
    const m = c.match(/rgba?\(([\d.]+),\s*([\d.]+),\s*([\d.]+)(?:,\s*([\d.]+))?/);
    if (!m || m[4] === "0") return null;
    const [r, g, b] = [m[1], m[2], m[3]].map((v) => v / 255);
    const hi = Math.max(r, g, b), lo = Math.min(r, g, b), l = (hi + lo) / 2, d = hi - lo;
    const s = d ? d / (1 - Math.abs(2 * l - 1)) : 0;
    const h = !d ? 0 : hi === r ? ((g - b) / d + 6) % 6 : hi === g ? (b - r) / d + 2 : (r - g) / d + 4;
    return [h * 60, s, l];
  };
  const css = ([h, s, l]) => `hsl(${h.toFixed(0)} ${(s * 100).toFixed(0)}% ${(l * 100).toFixed(0)}%)`;
  const marked = root.querySelectorAll("[style], [bgcolor], font[color]");
  const done = [...marked].map((n) => [n, getComputedStyle(n)]).map(([n, cs]) => [n, hsl(cs.backgroundColor), hsl(cs.color)]);
  for (const [n, bg, fg] of done) {
    if (bg && bg[2] > 0.6) n.style.backgroundColor = css([bg[0], bg[1] * 0.3, 0.1 + (1 - bg[2]) * 0.9]);
    if (fg && fg[2] < 0.45) n.style.color = css([fg[0], fg[1], 1 - fg[2] * 0.9]);
    if (n.hasAttribute("bgcolor")) n.removeAttribute("bgcolor");
  }
}

// A signature folds under "•••" as Outlook's: the one its mail program
// marked (Rust keeps the mark), else what follows the last closing words
// ("Atenciosamente,", "Abs", "Regards"…) when it is short, name and
// pictures included. Only the words stay in sight.
const SIGN_OFF = /^(atenciosamente|att|att\.|atte|abs|abs\.|abraços?|um abraço|grande abraço|obrigad[oa]s?|muito obrigad[oa]|grat[oa]|cordialmente|saudações|best|best regards|regards|kind regards|thanks|many thanks|thank you|cheers|saludos|un saludo|gracias)[\s,.!]*$/i;
function foldSignature(body) {
  let part = null;
  const marked = body.querySelector(".ttuyrmsh-sig");
  if (marked) {
    part = document.createDocumentFragment();
    part.appendChild(marked.cloneNode(true));
    marked.replaceWith(Object.assign(document.createElement("span"), { className: "sig-at" }));
  } else {
    let last = null;
    const walk = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) if (SIGN_OFF.test(n.data.trim())) last = n;
    if (!last || !body.lastChild) return;
    const range = document.createRange();
    range.setStartAfter(last);
    range.setEndAfter(body.lastChild);
    const words = range.toString().trim();
    const pictures = range.cloneContents().querySelectorAll("img").length;
    // short, or it is more than a signature
    if ((!words && !pictures) || words.length > 700) return;
    part = range.extractContents();
    range.insertNode(Object.assign(document.createElement("span"), { className: "sig-at" }));
  }
  const at = body.querySelector(".sig-at");
  const sig = el("div", "sig");
  sig.hidden = true;
  sig.appendChild(part);
  // the line break after the closing words is not the signature's
  for (let n = sig.firstChild; n; ) {
    if (n.nodeType === 3 && !n.data.trim()) {
      const up = n.parentNode;
      n.remove();
      n = up.firstChild;
    } else if (n.nodeName === "BR") {
      n.remove();
      break;
    } else if (n.nodeType === 1 && n.firstChild) n = n.firstChild;
    else break;
  }
  finishSig(at, sig);
}

function finishSig(at, sig) {
  const more = el("button", "sig-more", "•••");
  more.title = t("Show the signature");
  more.addEventListener("click", (e) => {
    e.stopPropagation();
    sig.hidden = !sig.hidden;
    more.title = sig.hidden ? t("Show the signature") : t("Hide the signature");
  });
  at.replaceWith(more, sig);
}

// a new e-mail: the people's lines, then its subject
function drawNewTo(box) {
  const lines = [mailLineOf("to", t("To"))];
  for (const k of ["cc", "bcc"]) if (mailTo[k].length || mailTo.shown.has(k)) lines.push(mailLineOf(k, k === "cc" ? "Cc" : t("Bcc")));
  const more = el("span", "mail-more");
  for (const k of ["cc", "bcc"]) {
    if (mailTo[k].length || mailTo.shown.has(k)) continue;
    const b = el("button", "mail-add", k === "cc" ? "Cc" : t("Bcc"));
    b.addEventListener("click", () => {
      mailTo.shown.add(k);
      drawMailTo();
      $("mail-to").querySelector(`[data-k="${k}"] input`).focus();
    });
    more.appendChild(b);
  }
  lines[0].appendChild(more);
  const subject = el("div", "mail-line mail-subject");
  const input = el("input");
  input.placeholder = t("Subject");
  input.value = mailTo.subject || "";
  input.addEventListener("input", () => {
    mailTo.subject = input.value;
    $("mail-title").textContent = input.value.trim() || t("New e-mail");
  });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      compose.focus();
    }
  });
  subject.appendChild(input);
  box.replaceChildren(...lines, subject);
}

// an e-mail of its own, from the new-chat menu
function newMail() {
  if (!LIVE) return toast(t("Offline: showing the cache"));
  closeResults();
  closePanel();
  closeSide();
  if (current) {
    if (schedAt) clearSched();
    stashDraft(current);
    current = null;
    for (const li of $("chats").querySelectorAll(".chat.on")) li.classList.remove("on");
  }
  if (mailbox.open) stashMail();
  const key = "new:mail";
  mailbox.open = { row: { conversation: key, subject: "", people: [], emails: [] }, folder: null, got: [], fresh: true };
  markMailRows();
  composerToMail(true);
  $("conv").hidden = true;
  $("empty").hidden = true;
  $("mailconv").hidden = false;
  const d = mailDrafts.get(key);
  $("mail-title").textContent = (d && d.subject && d.subject.trim()) || t("New e-mail");
  $("mail-avatar").replaceWith(Object.assign(el("div", "avatar"), { id: "mail-avatar" }));
  $("mail-avatar").appendChild(icon("envelope-simple"));
  const empty = el("div", "fresh-empty");
  empty.append(el("b", null, t("A new e-mail")), el("p", null, t("Who it goes to and the subject below, then your words.")));
  $("mail-msgs").replaceChildren(empty);
  if (d) {
    mailTo = { how: "new", to: d.to, cc: d.cc, bcc: d.bcc, shown: d.shown, subject: d.subject };
    setEditor(d.html);
    attachments = d.attachments;
  } else {
    mailTo = { how: "new", to: [], cc: [], bcc: [], shown: new Set(), subject: "" };
    setEditor("");
    attachments = [];
  }
  drawAttachments();
  drawMailTo();
  tellViewing();
  setTimeout(() => $("mail-to").querySelector("input").focus(), 0);
}

// a line of people: their chips, then a box to add one
function mailLineOf(k, label) {
  const line = el("div", "mail-line");
  line.dataset.k = k;
  line.appendChild(el("span", "lbl", label));
  for (const p of mailTo[k]) {
    const chip = el("span", "mail-chip", p.name || p.email);
    chip.title = p.email;
    const x = el("button", "x", "×");
    x.setAttribute("aria-label", t("Remove"));
    x.addEventListener("click", () => {
      mailTo[k] = mailTo[k].filter((q) => q !== p);
      drawMailTo();
    });
    chip.appendChild(x);
    line.appendChild(chip);
  }
  const input = el("input");
  input.type = "text";
  input.spellcheck = false;
  input.setAttribute("aria-label", label);
  let timer = null;
  const add = (p) => {
    if (!mailTo[k].some((q) => sameMail(p, q))) mailTo[k].push(p);
    closeMenu();
    drawMailTo();
    $("mail-to").querySelector(`[data-k="${k}"] input`).focus();
  };
  // what you typed, as an address
  const typed = () => {
    const v = input.value.trim().replace(/[;,]$/, "");
    if (/^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(v)) return add({ name: v, email: v }), true;
    return false;
  };
  input.addEventListener("input", () => {
    clearTimeout(timer);
    if (/[;,]$/.test(input.value)) return void typed();
    const q = input.value.trim();
    timer = setTimeout(async () => {
      const found = await invoke("mail_people", { q }).catch(() => []);
      if (input.value.trim() !== q || document.activeElement !== input) return;
      if (!found.length) return closeMenu();
      showMenu(found.map((p) => ({ icon: avatar(p.name, "one", null, p.email), label: `${p.name} · ${p.email}`, act: () => add(p) })), input);
      input.focus();
    }, 250);
  });
  input.addEventListener("keydown", (e) => {
    if ((e.key === "Enter" || e.key === "Tab") && input.value.trim()) {
      const first = document.querySelector(".menu .mi");
      if (first && !typed()) {
        e.preventDefault();
        first.click();
      } else if (e.key === "Enter") e.preventDefault();
    } else if (e.key === "Backspace" && !input.value && mailTo[k].length) {
      mailTo[k].pop();
      drawMailTo();
      $("mail-to").querySelector(`[data-k="${k}"] input`).focus();
    } else if (e.key === "Escape") closeMenu();
  });
  input.addEventListener("blur", () => setTimeout(() => input.isConnected && input.value.trim() && typed(), 150));
  line.appendChild(input);
  line.addEventListener("click", (e) => e.target === line && input.focus());
  return line;
}

// sent from the box while a thread is open (sendNow, app.js)
async function sendMail() {
  const o = mailbox.open;
  if (!o || (isEmpty() && !attachments.length)) return;
  const target = o.fresh ? { id: "" } : mailTarget(o.got);
  if (!target) return toast(t("Wait for the e-mail to load"));
  const d = mailTo;
  if (!d.to.length && !d.cc.length && !d.bcc.length) {
    $("mail-to").querySelector("input").focus();
    return toast(t("Who is it to?"));
  }
  const { html, images } = composed();
  const files = [...images.map((i) => ({ path: i.path, name: i.name, at: i.at })), ...attachments.map((a) => ({ path: a.path, name: a.name, at: null }))];
  const written = compose.innerHTML, kept = attachments;
  setEditor("");
  attachments = [];
  drawAttachments();
  // at once in the thread, faded until Outlook has it
  const echo = drawMessage({ id: "mail:sending", mine: true, sender: "", ms: Date.now(), html: withPasted(html, images), reactions: [], files: [], links: [] }, true);
  echo.classList.add("mail", "pending");
  const wrap = el("div", "item");
  wrap.appendChild(echo);
  $("mail-msgs").appendChild(wrap);
  const scroller = $("mail-msgs").closest(".messages");
  scroller.scrollTop = scroller.scrollHeight;
  try {
    await invoke("mail_send", { id: target.id, how: d.how, html, to: d.to, cc: d.cc, bcc: d.bcc, files, subject: d.subject || "" });
    mailDrafts.delete(o.row.conversation);
    if (o.fresh) {
      // sent: it shows in your Sent Items; the place is free again
      toast(t("Sent"));
      if (mailbox.open === o) {
        mailTo = null;
        closeMail();
      }
      return;
    }
    if (mailbox.open === o) {
      // the next answer goes to the newest again
      setContext(null);
      mailTo = { how: "all", target: null, bcc: [], shown: new Set() };
      mailTo = { ...mailTo, ...mailPeopleFor("all", mailTarget(o.got)) };
      drawMailTo();
    }
    toast(t("Sent"));
    // Outlook files it in a moment
    setTimeout(() => mailbox.open === o && reloadThread(), 2500);
    setTimeout(() => syncMail(o.folder), 2500);
  } catch (e) {
    wrap.remove();
    if (mailbox.open === o) {
      setEditor(written);
      attachments = kept;
      drawAttachments();
    }
    toast(t("Couldn't send: {0}", { 0: e }));
  }
}

// what is unread, chats and e-mail, on the app's icon and in the title
let unreadShown = -1;
function tellUnread() {
  if (!LIVE) return;
  const shown = new Set(mailSections().map((m) => m.key.slice(5)));
  const mail = (mailbox.folders || []).filter((f) => shown.has(f.id)).reduce((n, f) => n + f.unread, 0);
  const n = chats.filter((c) => c.unread && !c.muted && !c.hidden).length + mail;
  if (n === unreadShown) return;
  unreadShown = n;
  invoke("set_unread", { n }).catch(() => {});
}

// "Replying to …" closed: the box answers the newest again
$("context-x").addEventListener("click", () => {
  if (!mailbox.open || !mailTo || !mailTo.target || mailTo.how === "new") return;
  mailTo = { ...mailTo, target: null, ...mailPeopleFor(mailTo.how, null) };
  mailTo = { ...mailTo, ...mailPeopleFor(mailTo.how, mailTarget(mailbox.open.got)) };
  drawMailTo();
});

// a saved e-mail, as the block's other rows: who, when, its subject and
// start; its reminder; a click opens it at that message
function savedMailLi(s) {
  const open = mailbox.open && mailbox.open.row.conversation === s.conversation;
  const li = el("li", "chat mail saved-mail" + (open ? " on" : ""));
  li.setAttribute("role", "option");
  li.saved = s;
  const name = el("span", "name");
  name.appendChild(el("span", "t", s.subject || t("(no subject)")));
  const who = s.sender || s.email;
  // its reminder: an alarm by the subject (red once past), the time on hover
  if (s.reminder_ms) {
    const a = icon("alarm");
    if (s.reminder_ms < Date.now()) a.classList.add("over");
    name.appendChild(a);
    li.title = t("Reminder {0}", { 0: dateText(new Date(s.reminder_ms), { weekday: "short", day: "numeric", hour: HOUR, minute: "2-digit" }) });
  }
  li.append(avatar(who, "one", null, s.email), name, el("span", "when", listTime(s.ms)), el("span", "prev", [who, s.preview].filter(Boolean).join(": ")));
  return li;
}

// its menu: the reminder (Outlook's), and out of Saved
function savedMailMenu(s, anchor) {
  const run = (act, atMs, done) => async () => {
    try {
      await invoke("mail_message_act", { id: s.id, act, atMs: atMs || null });
      toast(done);
    } catch (e) {
      toast(t("Couldn't: {0}", { 0: e }));
    }
    loadMailSaved();
  };
  showMenu([
    { icon: "alarm", label: s.reminder_ms ? t("Remind me later") : t("Remind me"), sub: () => remindTimes((ms) => run("remind", ms, t("I'll remind you {0}", { 0: dateLabel(ms) }))()) },
    s.reminder_ms && { icon: "check", label: t("Mark as completed"), act: run("complete", null, t("Completed")) },
    s.reminder_ms && { icon: "alarm", label: t("Remove the reminder"), act: run("noremind", null, t("Removed")) },
    "-",
    { icon: "bookmark-simple", label: t("Remove from saved"), act: run("unflag", null, t("Removed from saved")) },
  ].filter(Boolean), anchor);
}

// a saved e-mail's thread, at that message, lit a moment as a chat's jump
function openSavedMail(s) {
    const row = { conversation: s.conversation, subject: s.subject, people: [s.sender], emails: [s.email], unread: 0, count: 1 };
    fromSide(async () => {
      await openThread(row, s.folder || null);
      // to that message, lit a moment, as a chat's jump
      const it = [...$("mail-msgs").querySelectorAll(".msg")].find((x) => x.msg && x.msg.id === "mail:" + s.id);
      const item = it && it.closest(".item");
      if (item) {
        item.scrollIntoView({ block: "center" });
        item.classList.add("flash");
        setTimeout(() => item.classList.remove("flash"), 1600);
      }
    });
}

