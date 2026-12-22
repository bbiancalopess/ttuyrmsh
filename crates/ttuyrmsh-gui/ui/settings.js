// Settings, as Teams' (Settings and more > Settings): a page with its
// sections on the left: what is everyone's (language, do not disturb, the
// room it takes), appearance, then one per platform (chats, e-mail,
// calendar, tasks, AI) with its account, its features and its storage;
// the keyboard shortcuts, and about. Kept in localStorage (how long the
// cache keeps, in the cache); notifications go to Rust (alerts.rs).

"use strict";

const PREF = {
  get: (k, d) => localStorage.getItem(k) ?? d,
  set: (k, v) => localStorage.setItem(k, v),
};

// ---- applied at start ------------------------------------------------------------

function applyLook() {
  document.body.classList.toggle("compact", PREF.get("density", "comfy") === "compact");
  document.body.classList.toggle("previews", PREF.get("previews", "0") === "1");
  document.documentElement.style.zoom = PREF.get("zoom", "1");
}

function sendNotifyPrefs() {
  const dnd = (!!myPresence && /^(DoNotDisturb|Presenting|Focusing)$/.test(myPresence.availability)) || pausedUntil() > 0;
  invoke("notify_prefs", {
    chats: PREF.get("notify", "all"),
    meetings: PREF.get("notifyMeetings", "1") === "1",
    preview: PREF.get("notifyPreview", "1") === "1",
    style: PREF.get("notifyStyle", "grouped"),
    dnd,
  }).catch(() => {});
}

applyLook();
sendNotifyPrefs();
setInterval(sendNotifyPrefs, 60e3); // the status may change elsewhere

// Ctrl+= / Ctrl+- / Ctrl+0: zoom, as Teams
const ZOOMS = ["0.8", "0.9", "1", "1.1", "1.25", "1.5"];
document.addEventListener("keydown", (e) => {
  if (!e.ctrlKey || e.altKey) return;
  const at = ZOOMS.indexOf(PREF.get("zoom", "1"));
  let z = null;
  if (e.key === "=" || e.key === "+") z = ZOOMS[Math.min(ZOOMS.length - 1, at + 1)];
  else if (e.key === "-") z = ZOOMS[Math.max(0, at - 1)];
  else if (e.key === "0") z = "1";
  else if (e.key === ",") {
    e.preventDefault();
    return openSettings();
  }
  if (z === null) return;
  e.preventDefault();
  PREF.set("zoom", z);
  applyLook();
  toast(t("Zoom: {0}%", { 0: Math.round(Number(z) * 100) }));
});

// ---- the page --------------------------------------------------------------------

// as the app's blocks: what is everyone's first, then each platform's,
// each opening with its account (what it offers comes once there is one)
const SECTIONS = [
  ["general", "gear-six", t("General")],
  ["look", "paint-brush", t("Appearance and accessibility")],
  ["chats", "chat-circle-text", t("Chats")],
  ["mail", "envelope-simple", t("E-mail")],
  ["agenda", "calendar-blank", t("Agenda")],
  ["tasks", "kanban", t("Tasks")],
  ["ai", "sparkle", t("AI")],
  ["keys", "keyboard", t("Keyboard shortcuts")],
  ["about", "info", t("About ttuyrmsh")],
];

// as Teams': a page under the top bar, the sections on a grey pane at the
// left (About at its foot), the chosen one's title on top, its groups as
// cards
function openSettings(at) {
  closeMenu();
  document.querySelector(".settings-page")?.remove();
  const back = el("div", "settings-page");
  const card = back;
  const nav = el("nav", "set-nav");
  const navHead = el("div", "set-nav-head");
  navHead.appendChild(el("h2", null, t("Settings")));
  const head = el("div", "set-head");
  const title = el("h2");
  head.appendChild(title);
  const x = el("button", "icon-btn");
  x.appendChild(icon("x"));
  x.title = t("Close (Esc)");
  const close = () => {
    back.remove();
    document.removeEventListener("keydown", esc, true);
  };
  const esc = (e) => e.key === "Escape" && (e.stopPropagation(), close());
  document.addEventListener("keydown", esc, true);
  x.addEventListener("click", close);
  head.appendChild(x);
  const body = el("div", "set-body");
  const show = (id) => {
    if (!SECTION_BODY[id]) id = "general";
    for (const b of nav.querySelectorAll(".set-tab")) b.classList.toggle("on", b.dataset.id === id);
    title.textContent = SECTIONS.find(([s]) => s === id)[2];
    body.replaceChildren(...SECTION_BODY[id]());
    body.scrollTop = 0;
  };
  nav.appendChild(navHead);
  for (const [id, ic, label] of SECTIONS) {
    const b = el("button", "set-tab" + (id === "about" ? " foot" : ""));
    b.dataset.id = id;
    b.append(icon(ic), el("span", null, label));
    b.addEventListener("click", () => show(id));
    nav.appendChild(b);
  }
  const main = el("div", "set-main");
  main.append(head, body);
  card.append(nav, main);
  document.body.appendChild(back);
  show(at || "general");
}

// a titled group of settings
function group(title, hint, ...rows) {
  const g = el("section", "set-group");
  g.appendChild(el("h3", null, title));
  if (hint) g.appendChild(el("p", "hint", hint));
  g.append(...rows);
  return g;
}

// radio choices: [[value, label, hint?]], the current one, what a change does
function choices(name, items, now, change) {
  const box = el("div", "set-choices");
  for (const [v, label, hint] of items) {
    const row = el("label", "set-choice");
    const r = el("input");
    r.type = "radio";
    r.name = name;
    r.checked = v === now;
    r.addEventListener("change", () => change(v));
    const txt = el("span");
    txt.appendChild(el("span", null, label));
    if (hint) txt.appendChild(el("span", "hint", hint));
    row.append(r, txt);
    box.appendChild(row);
  }
  return box;
}

function toggle(label, hint, on, change) {
  const row = el("label", "set-toggle");
  const txt = el("span");
  txt.appendChild(el("span", null, label));
  if (hint) txt.appendChild(el("span", "hint", hint));
  const sw = el("input", "switch");
  sw.type = "checkbox";
  sw.checked = on;
  // Teams says the state by the switch
  const state = el("span", "set-state", on ? t("On") : t("Off"));
  sw.addEventListener("change", () => {
    state.textContent = sw.checked ? t("On") : t("Off");
    change(sw.checked);
  });
  row.append(txt, state, sw);
  return row;
}

// a small picture of the app, to show what a look setting does: the rail,
// the chat list (`list`), the conversation (`chat`); in `theme` (light,
// dark, or system: light and dark split along one diagonal)
function mini(theme, o = {}) {
  if (theme === "system") {
    const box = el("div", "mini-split");
    const dark = mini("dark", o);
    dark.classList.add("m-cut");
    box.append(mini("light", o), dark);
    return box;
  }
  const { list = true, chat = true, previews = false, density = "comfy", rows = 4 } = o;
  const m = el("div", `mini m-${theme} m-${density}`);
  const rail = el("span", "m-rail");
  for (let i = 0; i < 3; i++) rail.appendChild(el("span", "m-ico" + (i === 0 ? " on" : "")));
  m.appendChild(rail);
  if (list) {
    const l = el("div", "m-list");
    for (let i = 0; i < rows; i++) {
      const row = el("div", "m-row" + (i === 0 ? " on" : ""));
      const txt = el("span", "m-txt");
      txt.appendChild(el("span", "m-l1"));
      if (previews) txt.appendChild(el("span", "m-l2"));
      row.append(el("span", "m-av"), txt);
      l.appendChild(row);
    }
    m.appendChild(l);
  }
  if (chat) {
    const c = el("div", "m-chat");
    c.appendChild(el("span", "m-head"));
    const msgs = el("div", "m-msgs");
    for (const [who, w] of [["other", 62], ["other", 40], ["mine", 55], ["other", 70], ["mine", 35], ["other", 48], ["other", 58], ["mine", 44], ["other", 36], ["mine", 60], ["other", 52]]) {
      const b = el("span", "m-b " + who);
      b.style.width = w + "%";
      msgs.appendChild(b);
    }
    c.append(msgs, el("span", "m-box"));
    m.appendChild(c);
  }
  return m;
}

// a choice as a picture above its name: [[value, label, picture]]
function picChoices(items, now, change) {
  const box = el("div", "pic-cards");
  for (const [v, label, pic] of items) {
    const b = el("button", "pic-card" + (v === now ? " on" : ""));
    b.append(pic, el("span", null, label));
    b.addEventListener("click", () => {
      for (const c of box.children) c.classList.toggle("on", c === b);
      change(v);
    });
    box.appendChild(b);
  }
  return box;
}

const lookTheme = () => (THEME === "system" ? (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light") : THEME);

// ---- the pieces several sections share ----------------------------------------------

// an account's line: its service, who, a detail, and Remove when it can go
function acctLine(ic, label, detail, remove, after) {
  const row = el("div", "acct-row");
  row.append(icon(ic), el("span", "acct-name", label), el("span", "hint", detail));
  if (remove) {
    const x = el("button", "btn small", t("Remove"));
    x.addEventListener("click", () => confirmDialog(t("Remove the account {0}?", { 0: label }), t("Remove"), async () => {
      try {
        await remove();
      } catch (e) {
        return toast(t("Couldn't: {0}", { 0: e }));
      }
      if (typeof loadWork === "function") loadWork();
      if (after) after();
    }));
    row.appendChild(x);
  }
  return row;
}

// a feature's switch: what it adds comes and goes at once
function featureToggle(f, label, hint, after) {
  return toggle(label, hint, featureOn(f), (on) => {
    localStorage.setItem("feature:" + f, on ? "1" : "0");
    document.body.classList.toggle("no-claude", !featureOn("claude"));
    drawChats();
    if (typeof drawTasks === "function") drawTasks();
    if (after) after(on);
  });
}

function addButton(label, run) {
  const b = el("button", "btn", label);
  b.addEventListener("click", run);
  return b;
}

// the Microsoft account you signed in with (its sign-out is on your
// picture's menu): Teams, Outlook's mail and calendar are all its
function microsoftAccount(what) {
  const me = el("div", "acct-list");
  const card = typeof myCard !== "undefined" && myCard;
  me.appendChild(acctLine("microsoft-teams-logo", window.__TTUYRMSH_MYNAME__ || "", [(card && card.email) || "", (card && card.company) || ""].filter(Boolean).join(" · ")));
  const view = addButton(t("View account"), () => invoke("open_url", { url: "https://myaccount.microsoft.com/" }).catch(() => {}));
  return group(t("Account"), what, me, view);
}

// the services' accounts, as Rust has them (work.rs)
const readAccounts = () => invoke("work_accounts").catch(() => ({ jira: [], github: [], claude_key: false, claude_found: false }));

// Storage's figures, read once for a section: [box, draw]
function storageBlock(fill) {
  const box = el("div");
  const draw = async () => {
    let s;
    try {
      s = await invoke("storage");
    } catch (e) {
      return box.replaceChildren(el("p", "hint", t("Couldn't read them: {0}", { 0: e })));
    }
    box.replaceChildren(...fill(s, draw));
  };
  box.appendChild(el("p", "hint", t("Loading…")));
  draw();
  return box;
}

// your choice of how long to keep, saved, what it drops dropped at once
async function saveKeep(keep, change) {
  const next = { ...keep, ...change };
  try {
    const p = await invoke("storage_keep", { keep: next });
    if (p.messages || p.mails) toast(t("Dropped {0} messages and {1} e-mails from this computer", { 0: p.messages.toLocaleString(LANG), 1: p.mails.toLocaleString(LANG) }));
  } catch (e) {
    toast(t("Couldn't: {0}", { 0: e }));
  }
  if (("mail_days" in change || "mail_mb" in change) && typeof loadFolders === "function") loadFolders();
}

const SECTION_BODY = {
  // what is everyone's: the language, do not disturb, the room it all takes
  general: () => {
    const KINDS = { chats: t("Chats"), mail: t("E-mail"), calendar: t("Calendar"), other: t("Other"), free: t("Dropped, to give back") };
    const store = storageBlock((s, draw) => {
      const sum = s.parts.reduce((n, [, b]) => n + b, 0) || 1;
      const bar = el("div", "store-bar");
      bar.append(...s.parts.filter(([, b]) => b > 0).map(([k, b]) => Object.assign(el("span", "sb-" + k), { title: `${KINDS[k]}: ${storeSize(b)}`, style: `flex: ${b / sum}` })));
      const legend = el("div", "store-legend");
      legend.append(...s.parts.filter(([, b]) => b > 0).map(([k, b]) => {
        const it = el("span", "sl");
        it.append(el("i", "sb-" + k), el("span", null, KINDS[k]), el("b", null, storeSize(b)));
        return it;
      }));
      const compact = addButton(t("Give the room back to the disk"), async () => {
        compact.disabled = true;
        try {
          toast(t("Gave back {0}", { 0: storeSize(await invoke("storage_compact")) }));
        } catch (e) {
          toast(t("Couldn't: {0}", { 0: e }));
        }
        draw();
      });
      const browser = el("div", "acct-row");
      browser.append(icon("globe"), el("span", "acct-name", t("The browser of the login")), el("span", "hint", t("{0}, of which {1} are Teams web's caches", { 0: storeSize(s.browser), 1: storeSize(s.browser_cache) })));
      if (s.browser_cache > 0) {
        const b = addButton(t("Empty its caches"), async () => {
          try {
            toast(t("Gave back {0}", { 0: storeSize(await invoke("storage_clear_browser")) }));
          } catch (e) {
            toast(t("Couldn't: {0}", { 0: e }));
          }
          draw();
        });
        b.classList.add("small");
        b.title = t("You stay signed in: only Teams web's offline copy goes, and comes back when it opens there.");
        browser.appendChild(b);
      }
      const pics = el("div", "acct-row");
      pics.append(icon("smiley"), el("span", "acct-name", t("People's photos and emoji")), el("span", "hint", storeSize(s.pictures)));
      const others = el("div", "acct-list");
      others.append(browser, pics);
      return [el("p", "store-total", t("The cache takes {0} on the disk.", { 0: storeSize(s.file) })), bar, legend, compact, others];
    });
    return [
      group(t("Language"), t("The app's language; dates follow it. Messages are not translated."),
        choices("lang", Object.entries(LANGS).map(([k, n]) => [k, n]), LANG, (v) => {
          PREF.set("lang", v);
          location.reload();
        })),
      group(t("Do not disturb"), t("With your status on Do not disturb, Presenting or Focusing, only @mentions notify, as in Teams."), el("span")),
      group(t("On this computer"), t("A copy of what you see, so the app opens at once and search works offline. Everything here can be read again from Microsoft's services. How long each platform keeps is in its own section."), store),
    ];
  },
  look: () => {
    const themes = picChoices([
      ["light", t("Light"), mini("light")],
      ["dark", t("Dark"), mini("dark")],
      ["system", t("Follow the system"), mini("system")],
    ], THEME, (v) => {
      THEME = v;
      PREF.set("theme", v);
      applyTheme();
    });
    const zoom = el("select", "field");
    for (const z of ZOOMS) zoom.appendChild(Object.assign(el("option", null, Math.round(Number(z) * 100) + "%"), { value: z, selected: z === PREF.get("zoom", "1") }));
    // a message and its answer: the page itself zooms, so these show the size
    const sample = el("div", "zoom-sample");
    const say = (cls, text) => sample.appendChild(el("div", "zs-b " + cls, text));
    say("other", t("Can we look at the release at 3?"));
    say("mine", t("Sure, I'll send the link 👍"));
    zoom.addEventListener("change", () => {
      PREF.set("zoom", zoom.value);
      applyLook();
    });
    const zoomRow = el("div", "zoom-row");
    zoomRow.append(zoom, sample);
    return [
      group(t("Theme"), null, themes),
      group(t("Zoom"), t("Also Ctrl+= and Ctrl+-; Ctrl+0 goes back to 100%."), zoomRow),
    ];
  },
  // Teams: its account, the list, the messages, their notifications, how long they are kept
  chats: () => {
    const notify = (k) => (v) => {
      PREF.set(k, v);
      sendNotifyPrefs();
    };
    const keep = storageBlock((s, draw) => [
      storeKind("chats", s.chats, s.keep, async (c) => (await saveKeep(s.keep, c), draw()), s.keep.history),
      toggle(t("Read every chat's history in the background"), t("So that search finds old messages and chats open at once: a page every few seconds, while you don't type."), s.keep.history, async (on) => (await saveKeep(s.keep, { history: on }), draw())),
    ]);
    return [
      microsoftAccount(t("Chats and calls are your Microsoft account's, as in Teams.")),
      group(t("Chat list"), null, picChoices([
        ["0", t("Names only"), mini(lookTheme(), { chat: false, rows: 5 })],
        ["1", t("With the last message"), mini(lookTheme(), { chat: false, previews: true, rows: 5 })],
      ], PREF.get("previews", "0"), (v) => {
        PREF.set("previews", v);
        applyLook();
      })),
      group(t("Chat density"), null, picChoices([
        ["comfy", t("Comfy"), mini(lookTheme(), { list: false, density: "comfy" })],
        ["compact", t("Compact"), mini(lookTheme(), { list: false, density: "compact" })],
      ], PREF.get("density", "comfy"), (v) => {
        PREF.set("density", v);
        applyLook();
      })),
      group(t("Notifications"), t("Desktop notifications, when the chat isn't the one in front of you. Muted chats only notify @mentions."),
        choices("notify", [
          ["all", t("All messages")],
          ["mentions", t("Only @mentions and calls")],
          ["off", t("Off")],
        ], PREF.get("notify", "all"), notify("notify")),
        toggle(t("Show message preview"), t("The text of the message in the notification"), PREF.get("notifyPreview", "1") === "1", (on) => notify("notifyPreview")(on ? "1" : "0"))),
      group(t("Notification style"), t("How messages from each chat are grouped in the notification list."),
        choices("notifyStyle", [
          ["grouped", t("Grouped by chat, with recent messages"), t("One card per chat listing the latest messages; expands to read them. Adds about 1 MB of memory.")],
          ["latest", t("Grouped by chat, last message only"), t("One card per chat, updated to show only the newest message. Adds only 0.1–0.2 MB of memory.")],
          ["separate", t("One notification per message"), t("A separate card for every message. Adds about 0.1 MB of memory.")],
        ], PREF.get("notifyStyle", "grouped"), notify("notifyStyle"))),
      group(t("Kept on this computer"), t("Older messages leave this computer; scrolling a chat back to them reads them from Teams again. Your notes and saved messages stay."), keep),
    ];
  },
  // Outlook's mail: on with the same account; then how long it is kept
  mail: () => {
    const rest = el("div");
    const fill = () => {
      if (!featureOn("mail")) return rest.replaceChildren();
      rest.replaceChildren(fromOutlook(outlookMailGroups), group(t("Kept on this computer"), t("Older e-mails leave this computer and its list; they stay in Outlook."),
        storageBlock((s, draw) => [storeKind("mail", s.mail, s.keep, async (c) => (await saveKeep(s.keep, c), draw()))])));
    };
    fill();
    return [
      microsoftAccount(t("Outlook's mail, with the same Microsoft account.")),
      group(t("E-mail"), null, featureToggle("mail", t("Show e-mail"), t("Your Outlook folders and your saved e-mails, in a block of their own under the chats."), () => {
        if (typeof loadMailSaved === "function") loadMailSaved();
        fill();
      })),
      rest,
    ];
  },
  // Outlook's calendar: the pane and its reminders
  agenda: () => [
    microsoftAccount(t("Outlook's calendar, with the same Microsoft account.")),
    group(t("Calendar"), null,
      toggle(t("Show the calendar on the right"), t("Your agenda from Outlook, next to the chat"), agenda.open, (on) => setAgenda(on))),
    fromOutlook(outlookAgendaGroups),
    group(t("Notifications"), null,
      toggle(t("Meeting reminders"), t("At the reminder time Outlook has for each meeting"), PREF.get("notifyMeetings", "1") === "1", (on) => {
        PREF.set("notifyMeetings", on ? "1" : "0");
        sendNotifyPrefs();
      })),
  ],
  // Jira and GitHub: each its accounts first; its lists once there is one
  tasks: () => {
    const jira = el("div");
    const github = el("div");
    const draw = async () => {
      const acc = await readAccounts();
      const jl = el("div", "acct-list");
      jl.append(...acc.jira.map((a) => acctLine("kanban", a.email, a.site.replace(/^https?:\/\//, ""), () => invoke("work_remove_jira", { key: a.key }), draw)));
      const gl = el("div", "acct-list");
      gl.append(...acc.github.map((a) => acctLine("github-logo", a.login, a.from === "gh" ? t("no token: the gh program's login") : t("token"), a.from === "token" ? () => invoke("work_remove_github", { login: a.login }) : null, draw)));
      jira.replaceChildren(group(t("Jira"), t("Lists of issues from a JQL filter. One account per site and e-mail, each with an API token."),
        ...(acc.jira.length ? [jl, featureToggle("jira", t("Show Jira lists"))] : [el("p", "hint", t("No Jira account yet."))]),
        addButton(t("Add a Jira account"), () => addJiraAccount(draw))));
      github.replaceChildren(group(t("GitHub"), t("Lists of issues and pull requests from a filter. One token per account (the company's, your own…); without one, the gh program's login, if there is one."),
        ...(acc.github.length ? [gl, featureToggle("github", t("Show GitHub lists"))] : [el("p", "hint", t("No GitHub account yet."))]),
        addButton(t("Add a GitHub account"), () => addGithubAccount(draw))));
    };
    jira.appendChild(el("p", "hint", t("Loading…")));
    draw();
    return [jira, github];
  },
  // Claude: how it answers (an API key, or the claude program's login);
  // its features once it can
  ai: () => {
    const box = el("div");
    const draw = async () => {
      const acc = await readAccounts();
      const how = el("div", "acct-list");
      how.appendChild(acc.claude_key
        ? acctLine("sparkle", t("Anthropic API key"), t("set"), () => invoke("work_set_claude", { key: "" }), draw)
        : el("p", "hint", acc.claude_found ? t("No API key: Claude runs with the claude program's own login.") : t("No API key, and the claude program isn't installed: Claude's features won't answer.")));
      const can = acc.claude_key || acc.claude_found;
      box.replaceChildren(
        group("Claude", t("Summaries, rewrites and questions about messages and e-mails."), how, addButton(t("Set an API key"), () => addClaudeKey(draw))),
        ...(can ? [group(t("Features"), null, featureToggle("claude", t("Show Claude's features"), t("Ask Claude on messages and e-mails, summaries, rewrites in the box, and the Agents view.")))] : []),
      );
    };
    box.appendChild(el("p", "hint", t("Loading…")));
    draw();
    return [box];
  },
  keys: () => {
    const rows = [
      ["Ctrl+E", t("Search")], ["Ctrl+F", t("Search in this chat")], ["Ctrl+N", t("New chat")],
      ["Alt+↑ / Alt+↓", t("Previous or next chat")], ["Ctrl+Alt+G", t("Go to a chat")],
      ["Enter", t("Send")], ["Shift+Enter", t("New line")], ["↑", t("Edit your last message")],
      ["Ctrl+B / I / U", t("Bold, italic, underline")], ["Esc", t("Close, or cancel the reply")],
      ["Ctrl+T", t("Ask Claude about the last message")],
      ["Ctrl+= / Ctrl+- / Ctrl+0", t("Zoom")], ["Ctrl+,", t("Settings")],
    ];
    const tbl = el("table", "keys");
    for (const [k, what] of rows) {
      const tr = el("tr");
      const kd = el("td");
      kd.appendChild(el("kbd", null, k));
      tr.append(kd, el("td", null, what));
      tbl.appendChild(tr);
    }
    return [group(t("Keyboard shortcuts"), null, tbl)];
  },
  about: () => {
    const v = el("p", null, "…");
    invoke("about").then((a) => (v.textContent = t("Version {0}", { 0: a.version }))).catch(() => {});
    return [group("ttuyrmsh", t("A light Teams client: chats, calendar and people, from the same core as the terminal app."), v)];
  },
};

// ---- Settings › Storage: a kind's room over time ----------------------------------
// The chats' (or the e-mails') bytes piled up from their oldest day to today.
// A limit, by time or by size, is a vertical line where it cuts: what it
// drops dashed; days that already went (the cache remembers what they
// took) grey, or hatched when the limit brings them back. Choosing only
// shows it: Apply does it.

const DAY = 86400e3;
const storeSize = (n) => (n >= 1e9 ? `${(n / 1e9).toLocaleString(LANG, { maximumFractionDigits: 1 })} GB` : n >= 1e6 ? `${(n / 1e6).toLocaleString(LANG, { maximumFractionDigits: n < 10e6 ? 1 : 0 })} MB` : `${Math.max(1, Math.round(n / 1e3))} KB`);

// the limits on offer: "0" none, "d<days>" by time, "m<MB>" by size
const STORE_LIMITS = () => [
  ["0", t("Everything")],
  ["d365", t("The last year")], ["d182", t("The last 6 months")], ["d91", t("The last 3 months")], ["d30", t("The last month")],
  ["m1000", t("Up to {0}", { 0: "1 GB" })], ["m500", t("Up to {0}", { 0: "500 MB" })], ["m250", t("Up to {0}", { 0: "250 MB" })], ["m100", t("Up to {0}", { 0: "100 MB" })], ["m50", t("Up to {0}", { 0: "50 MB" })],
];

const limitOf = (keep, kind) => {
  const days = kind === "chats" ? keep.chat_days : keep.mail_days;
  const mb = kind === "chats" ? keep.chat_mb : keep.mail_mb;
  return mb ? "m" + mb : days ? "d" + days : "0";
};
const limitKeep = (kind, v) => {
  const n = Number(v.slice(1)) || 0;
  const days = v[0] === "d" ? n : 0, mb = v[0] === "m" ? n : 0;
  return kind === "chats" ? { chat_days: days, chat_mb: mb } : { mail_days: days, mail_mb: mb };
};

// where limit `v` cuts (ms; null: nowhere), as Rust's keep.rs does
function storeCut(h, v) {
  if (v === "0") return null;
  if (v[0] === "d") return Date.now() - Number(v.slice(1)) * DAY;
  const limit = Number(v.slice(1)) * 1e6;
  let sum = 0;
  for (let i = h.days.length - 1; i >= 0; i--) {
    sum += h.days[i][2] * h.scale;
    if (sum > limit) return (h.days[i][0] + 1) * DAY;
  }
  return null;
}

// what limit `v` keeps, drops and brings back (bytes on the disk)
function storeSums(h, cut) {
  let kept = 0, drop = 0, back = 0;
  for (const [day, held, known] of h.days) {
    if (cut !== null && (day + 1) * DAY <= cut) drop += held * h.scale;
    else (kept += known * h.scale), (back += (known - held) * h.scale);
  }
  return { kept, drop, back };
}

function storeKind(kind, h, keep, save, history) {
  const box = el("div");
  const now = limitOf(keep, kind);
  let pick = now;
  const select = el("select", "field");
  for (const [v, label] of STORE_LIMITS()) select.appendChild(Object.assign(el("option", null, label), { value: v, selected: v === now }));
  const head = el("div", "store-pick");
  head.append(el("label", "set-field", kind === "chats" ? t("Keep the messages of") : t("Keep the e-mails of")), select);
  const chart = el("div", "store-chart");
  const note = el("p", "store-note");
  const apply = el("button", "btn primary", t("Apply"));
  apply.hidden = true;
  const foot = el("div", "store-foot");
  foot.append(note, apply);
  box.append(head, chart, foot);
  if (!h.days.length) {
    chart.replaceWith(el("p", "hint", t("Nothing kept yet.")));
    note.textContent = "";
  }
  const redraw = () => {
    const cut = storeCut(h, pick);
    if (h.days.length) chart.replaceChildren(...storeChart(h, cut));
    const { kept, drop, back } = storeSums(h, cut);
    const parts = [t("Keeps ≈ {0}", { 0: storeSize(kept) })];
    if (cut !== null) parts.push(t("from {0}", { 0: dateText(new Date(cut), { day: "numeric", month: "short", year: "numeric" }) }));
    if (drop > 0) parts.push(t("≈ {0} leave", { 0: storeSize(drop) }));
    if (back > 1e5) parts.push(kind === "chats"
      ? (history ? t("≈ {0} come back, little by little, from Teams", { 0: storeSize(back) }) : t("≈ {0} come back as you scroll to them", { 0: storeSize(back) }))
      : t("≈ {0} come back, as the folders are read again", { 0: storeSize(back) }));
    note.textContent = parts.join(" · ");
    apply.hidden = pick === now;
  };
  select.addEventListener("change", () => {
    pick = select.value;
    redraw();
  });
  apply.addEventListener("click", () => save(limitKeep(kind, pick)));
  redraw();
  return box;
}

// the chart: [svg, its axis, the hover's guide]
let storeCharts = 0;
function storeChart(h, cut) {
  const W = 1000, H = 120;
  const uid = "st" + ++storeCharts + "-";
  const days = h.days;
  const first = days[0][0], last = Math.max(days[days.length - 1][0], Math.floor(Date.now() / DAY));
  const span = Math.max(1, last - first);
  const x = (day) => ((day - first) / span) * W;
  // piled up from the oldest: [x, total so far]
  let sum = 0;
  const pts = [[x(first), 0]];
  for (const [day, , known] of days) {
    pts.push([x(day), sum]);
    sum += known * h.scale;
    pts.push([x(day + 1), sum]);
  }
  pts.push([W, sum]);
  const y = (v) => H - (v / (sum || 1)) * (H - 6);
  const line = pts.map(([a, b], i) => `${i ? "L" : "M"}${a.toFixed(1)},${y(b).toFixed(1)}`).join("");
  const area = `${line}L${W},${H}L0,${H}Z`;
  // where what is held begins (older: already gone, remembered)
  const held = days.find((d) => d[1] > 0);
  const hereX = held ? x(held[0]) : W;
  const cutX = cut === null ? -1 : Math.max(0, Math.min(W, x(cut / DAY)));
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("preserveAspectRatio", "none");
  const add = (tag, attrs, parent = svg) => {
    const n = document.createElementNS(ns, tag);
    for (const [k, v] of Object.entries(attrs)) n.setAttribute(k, v);
    parent.appendChild(n);
    return n;
  };
  const defs = add("defs", {});
  const hatch = add("pattern", { id: uid + "hatch", width: 6, height: 6, patternUnits: "userSpaceOnUse", patternTransform: "rotate(45)" }, defs);
  add("rect", { width: 2, height: 6, class: "st-hatch" }, hatch);
  // four kinds of day, each the area clipped to its stretch
  const band = (x0, x1, cls) => {
    if (x1 <= x0) return;
    const id = uid + cls;
    const clip = add("clipPath", { id }, defs);
    add("rect", { x: x0, y: 0, width: x1 - x0, height: H }, clip);
    add("path", { d: area, class: "st-area " + cls, "clip-path": `url(#${id})`, ...(cls === "s-back" ? { fill: `url(#${uid}hatch)` } : {}) });
    add("path", { d: line, class: "st-line " + cls, "clip-path": `url(#${id})`, "vector-effect": "non-scaling-stroke" });
  };
  const lo = Math.min(cutX, hereX), hi = Math.max(cutX, hereX);
  if (cutX < 0) {
    band(0, hereX, "s-back");
    band(hereX, W, "s-kept");
  } else {
    band(0, lo, "s-gone");
    band(lo, hi, cutX < hereX ? "s-back" : "s-drop");
    band(hi, W, "s-kept");
  }
  if (cutX >= 0) add("line", { x1: cutX, x2: cutX, y1: 0, y2: H, class: "st-cut", "vector-effect": "non-scaling-stroke" });
  // the years along the bottom
  const axis = el("div", "store-axis");
  const y0 = new Date(first * DAY).getFullYear(), y1 = new Date(last * DAY).getFullYear();
  for (let yr = y0 + 1; yr <= y1; yr++) {
    const at = x(Date.UTC(yr, 0, 1) / DAY) / W;
    if (at > 0.03 && at < 0.97) axis.appendChild(Object.assign(el("span", null, String(yr)), { style: `left: ${at * 100}%` }));
  }
  // over it: the day under the mouse, and what keeping from it would take
  const top = el("span", "store-max", storeSize(sum));
  const guide = el("div", "store-guide");
  guide.hidden = true;
  const wrap = el("div", "store-svg");
  wrap.append(svg, top, guide);
  if (cutX >= 0) wrap.appendChild(Object.assign(el("span", "store-cutlabel", t("cut")), { style: `left: ${(cutX / W) * 100}%` }));
  wrap.addEventListener("mousemove", (e) => {
    const r = wrap.getBoundingClientRect();
    const at = Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
    const day = first + at * span;
    let from = 0;
    for (const [d, , known] of days) if (d >= Math.floor(day)) from += known * h.scale;
    guide.hidden = false;
    guide.style.left = at * 100 + "%";
    guide.dataset.side = at > 0.6 ? "left" : "right";
    guide.textContent = t("From {0}: ≈ {1}", { 0: dateText(new Date(day * DAY), { day: "numeric", month: "short", year: "numeric" }), 1: storeSize(from) });
  });
  wrap.addEventListener("mouseleave", () => (guide.hidden = true));
  const legend = el("div", "store-legend small");
  for (const [cls, label] of [["s-kept", t("Kept")], ["s-drop", t("Leaves")], ["s-back", t("Comes back")], ["s-gone", t("Already gone")]]) {
    if (!svg.querySelector(".st-area." + cls)) continue;
    const it = el("span", "sl");
    it.append(el("i", "st-key " + cls), el("span", null, label));
    legend.appendChild(it);
  }
  return [wrap, axis, legend];
}

// ---- Outlook's own settings: read from Outlook, shown as they are there
// (not changed here yet: docs/settings-sync.md). Read once a minute at most.
let outlookRead = null;
function outlookSettings() {
  if (!outlookRead || Date.now() - outlookRead.at > 60e3) outlookRead = { at: Date.now(), got: invoke("outlook_settings").catch(() => null) };
  return outlookRead.got;
}

// Outlook's category colours, preset 0–24
const CATEGORY_COLORS = ["#e74856", "#f7630c", "#c19c00", "#fce100", "#16c60c", "#00b7c3", "#7a7574", "#0078d4", "#8764b8", "#c239b3", "#7e8c9a", "#4c5b6b", "#a19f9d", "#605e5c", "#3b3a39", "#a4262c", "#ca5010", "#8e562e", "#986f0b", "#0b6a0b", "#038387", "#5c7e10", "#004e8c", "#5c2e91", "#881798"];

// a setting as Outlook has it: its name, its value on the right
function readRow(label, value, hint) {
  const row = el("div", "set-toggle set-read");
  const txt = el("span");
  txt.appendChild(el("span", null, label));
  if (hint) txt.appendChild(el("span", "hint", hint));
  row.append(txt, el("span", "set-state", value));
  return row;
}

const onOff = (on) => (on ? t("On") : t("Off"));
const plainOf = (html) => new DOMParser().parseFromString(html || "", "text/html").body.textContent.replace(/\s+/g, " ").trim();
const whenOf = (ms) => dateText(new Date(ms), { day: "numeric", month: "short", hour: HOUR, minute: "2-digit" });

// a block filled once Outlook answers; `draw(s)` gives its groups
function fromOutlook(draw) {
  const box = el("div", "set-outlook");
  box.appendChild(el("p", "hint", t("Reading your settings from Outlook…")));
  outlookSettings().then((s) => {
    if (!s) return box.replaceChildren(el("p", "hint", t("Outlook did not answer; try again in a moment.")));
    box.replaceChildren(...draw(s));
  });
  return box;
}

const OUTLOOK_HINT = () => t("As they are in Outlook: a change made there shows here. Changing them from here comes next.");
const missing = () => el("p", "hint", t("Outlook did not give this one."));

function outlookMailGroups(s) {
  const a = s.auto_reply;
  const auto = a
    ? [
        readRow(t("Sent"),
          a.state === "on" ? t("Until you turn them off") : a.state === "scheduled" && a.start_ms && a.end_ms ? t("{0} to {1}", [whenOf(a.start_ms), whenOf(a.end_ms)]) : t("Off"),
          a.state === "off" ? null : { all: t("Also to everyone outside your organization"), contacts: t("Outside your organization, only to your contacts"), none: t("Only inside your organization") }[a.outside]),
      ]
    : [missing()];
  if (a && a.state !== "off" && plainOf(a.inside_html)) auto.push(el("p", "set-quote", plainOf(a.inside_html)));
  const m = s.mail;
  const reading = m
    ? [
        readRow(t("Mark as read"), m.mark_read === "never" ? t("Never by itself") : m.mark_read === "selection" ? t("When you move on to another") : m.mark_read_secs ? t("After {0} s open", [m.mark_read_secs]) : t("As soon as it opens")),
        readRow(t("Read receipts asked of you"), { always: t("Always send"), never: t("Never send"), ask: t("Ask each time") }[m.read_receipts]),
        readRow(t("Conversations"), m.newest_on_top ? t("Newest on top") : t("Oldest on top")),
        readRow(t("After moving or deleting"), { next: t("Open the next"), previous: t("Open the previous"), list: t("Back to the list") }[m.after_move]),
        readRow(t("Focused Inbox"), onOff(m.focused_inbox)),
        readRow(t("Undo send"), m.undo_send_secs ? t("{0} s", [m.undo_send_secs]) : t("Off")),
      ]
    : [missing()];
  const cats = el("div", "set-cats");
  for (const c of s.categories || []) {
    const chip = el("span", "set-cat", c.name);
    chip.style.setProperty("--cat", CATEGORY_COLORS[c.color] || "var(--fg2)");
    cats.appendChild(chip);
  }
  const rules = el("div", "set-rules");
  for (const r of s.rules || []) {
    const row = readRow(r.name, onOff(r.enabled));
    if (r.description) row.title = r.description;
    row.classList.toggle("off", !r.enabled);
    rules.appendChild(row);
  }
  const j = s.junk;
  return [
    group(t("Automatic replies"), OUTLOOK_HINT(), ...auto),
    group(t("Reading"), null, ...reading),
    group(t("Categories"), s.categories ? (s.categories.length ? null : t("You have none.")) : null, s.categories ? cats : missing()),
    group(t("Rules"), s.rules ? (s.rules.length ? t("In Outlook's order; hover one to see what it does.") : t("You have none.")) : null, s.rules ? rules : missing()),
    group(t("Junk e-mail"), null, ...(j
      ? [readRow(t("Junk filter"), onOff(j.enabled), j.trusted_only ? t("Only your safe senders reach the inbox") : null),
         readRow(t("Safe senders and domains"), String(j.safe_senders)),
         readRow(t("Blocked senders and domains"), String(j.blocked_senders))]
      : [missing()])),
  ];
}

function outlookAgendaGroups(s) {
  const c = s.calendar;
  if (!c) return [group(t("In Outlook"), OUTLOOK_HINT(), missing())];
  const hhmm = (min) => dateText(new Date(2000, 0, 1, Math.floor(min / 60), min % 60), { hour: HOUR, minute: "2-digit" });
  const day = (i, shape) => dateText(new Date(2000, 0, 2 + i), { weekday: shape });
  const days = [0, 1, 2, 3, 4, 5, 6].filter((i) => c.work_days & (1 << i));
  const run = days.length > 2 && days.every((d, k) => k === 0 || d === days[k - 1] + 1);
  return [
    group(t("In Outlook"), OUTLOOK_HINT(),
      readRow(t("Meetings last"), t("{0} min", [c.meeting_minutes])),
      readRow(t("Reminder"), c.reminders ? t("{0} min before", [c.reminder_minutes]) : t("Off")),
      readRow(t("Teams meeting in every event"), onOff(c.online_meeting_always)),
      readRow(t("Working hours"), `${hhmm(c.work_start)} – ${hhmm(c.work_end)}`, run ? `${day(days[0], "long")} – ${day(days.at(-1), "long")}` : days.map((d) => day(d, "short")).join(", ")),
      readRow(t("Week starts on"), day(c.week_start, "long")),
      readRow(t("Week numbers"), onOff(c.show_week_numbers)),
      readRow(t("Events from e-mail"), onOff(c.events_from_email), t("Flights, hotels and bookings Outlook finds in your mail"))),
  ];
}
