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

// "off" was a choice before Teams' "Mute all" took its place
if (PREF.get("notify", "all") === "off") PREF.set("notify", "mentions");

function sendNotifyPrefs() {
  const dnd = (!!myPresence && /^(DoNotDisturb|Presenting|Focusing)$/.test(myPresence.availability)) || pausedUntil() > 0;
  // Teams' notification options (this computer's copy of them, see adoptTeams)
  const inMeeting = !!myPresence && /^(InACall|InAConferenceCall|InAMeeting|Presenting)$/.test(myPresence.activity);
  const hush = PREF.get("teamsMute", "0") === "1" || (inMeeting && PREF.get("teamsInMeetings", "1") === "0");
  invoke("notify_prefs", {
    chats: PREF.get("notify", "all"),
    meetings: PREF.get("notifyMeetings", "1") === "1",
    preview: PREF.get("notifyPreview", "1") === "1",
    style: PREF.get("notifyStyle", "grouped"),
    dnd,
    hush,
    urgent: PREF.get("teamsUrgent", "0") === "1",
    sounds: PREF.get("teamsSounds", "1") === "1",
    mentions: PREF.get("teamsMentions", "banner"),
    reactions: PREF.get("teamsReactions", "feed"),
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
  closeMention(); // its list would stay over the page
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
      group(t("Chat list"), TEAMS_HINT(), picChoices([
        ["0", t("Names only"), mini(lookTheme(), { chat: false, rows: 5 })],
        ["1", t("With the last message"), mini(lookTheme(), { chat: false, previews: true, rows: 5 })],
      ], PREF.get("previews", "0"), (v) => setTeams("previews", v === "1"))),
      group(t("Chat density"), null, picChoices([
        ["comfy", t("Comfy"), mini(lookTheme(), { list: false, density: "comfy" })],
        ["compact", t("Compact"), mini(lookTheme(), { list: false, density: "compact" })],
      ], PREF.get("density", "comfy"), (v) => setTeams("compact", v === "compact"))),
      group(t("Opening a chat"), null, pickRow(t("A chat with unread messages opens at"), t("The \"New messages\" line shows either way"),
        [["1", t("The first unread message")], ["0", t("The newest message")]], PREF.get("teamsLastRead", "1"), (v) => setTeams("last_read", v === "1"))),
      group(t("Privacy"), null, teamsToggle(t("Read receipts"), t("Others see when you've read their messages, and you see when they've read yours"), "read_receipts")),
      group(t("Notifications"), TEAMS_HINT(),
        teamsToggle(t("Mute all notifications"), t("Except calls and meeting reminders, as in Teams."), "mute_all"),
        teamsToggle(t("Always let urgent messages through"), t("Even muted or in a meeting"), "urgent"),
        teamsToggle(t("Show message preview"), t("The text of the message in the notification"), "notify_preview"),
        teamsToggle(t("Play sounds"), null, "sounds"),
        teamsToggle(t("Notify during calls and meetings"), null, "in_meetings")),
      group(t("Which ones notify"), t("Desktop notifications, when the chat isn't the one in front of you; Teams' Activity follows the same choices. Muted chats only notify @mentions."),
        teamsToggle(t("Chat messages"), t("Off: only @mentions and calls"), "chat"),
        teamsPick(t("@mentions of you"), "mentions"),
        teamsPick(t("Likes and reactions to your messages"), "reactions")),
      group(t("Notification style"), t("How messages from each chat are grouped in the notification list."),
        choices("notifyStyle", [
          ["grouped", t("Grouped by chat, with recent messages"), t("One card per chat listing the latest messages; expands to read them. Adds about 1 MB of memory.")],
          ["latest", t("Grouped by chat, last message only"), t("One card per chat, updated to show only the newest message. Adds only 0.1–0.2 MB of memory.")],
          ["separate", t("One notification per message"), t("A separate card for every message.")],
        ], PREF.get("notifyStyle", "grouped"), notify("notifyStyle"))),
      group(t("Kept on this computer"), t("Older messages leave this computer; scrolling a chat back to them reads them from Teams again. Your notes and saved messages stay."), keep),
    ];
  },
  // Outlook's mail: on with the same account; then how long it is kept
  mail: () => {
    const rest = el("div");
    const fill = () => {
      if (!featureOn("mail")) return rest.replaceChildren();
      rest.replaceChildren(fromOutlook(outlookMailGroups), outlookRoom(), group(t("Kept on this computer"), t("Older e-mails leave this computer and its list; they stay in Outlook."),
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

// the mailbox's room in Outlook: used of what it may hold, the biggest folders
function outlookRoom() {
  const box = el("div", "out-room");
  box.appendChild(el("p", "hint", t("Loading…")));
  invoke("mail_storage").then((s) => {
    const rows = [];
    if (s.quota) {
      const bar = el("div", "out-room-bar" + (s.warn && s.used >= s.warn ? " full" : ""));
      const fill = el("span");
      fill.style.width = Math.min(100, (s.used / s.quota) * 100).toFixed(1) + "%";
      bar.appendChild(fill);
      rows.push(el("div", "out-room-total", t("{0} of {1} used", { 0: storeSize(s.used), 1: storeSize(s.quota) })), bar);
    } else rows.push(el("div", "out-room-total", t("{0} used", { 0: storeSize(s.used) })));
    const top = s.folders.slice(0, 8);
    const rest = s.folders.slice(8).reduce((n, f) => n + f[1], 0);
    const max = top.length ? top[0][1] : 1;
    const list = el("div", "out-room-list");
    for (const [name, bytes, count] of [...top, ...(rest ? [[t("Other folders"), rest, null]] : [])]) {
      const line = el("div", "out-room-line");
      const meter = el("span", "out-room-meter");
      const f = el("span");
      f.style.width = Math.max(1, (bytes / max) * 100).toFixed(1) + "%";
      meter.appendChild(f);
      line.append(el("span", "out-room-name", name), meter, el("span", "out-room-size", storeSize(bytes) + (count != null ? " · " + t("{0} e-mails", { 0: count.toLocaleString(LANG) }) : "")));
      list.appendChild(line);
    }
    rows.push(list);
    box.replaceChildren(...rows);
  }).catch((e) => box.replaceChildren(el("p", "hint fail", t("Outlook did not answer: {0}", { 0: e }))));
  return group(t("Room in Outlook"), t("Your mailbox in Outlook, not this computer: when it fills up, Outlook stops sending."), box);
}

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

// ---- Teams' own settings: the ones Teams keeps for your account (not per
// device). Read when the app opens: what Teams has wins over this
// computer's copy; a change here goes to Teams.
let teamsKnown = null;
const TEAMS_HINT = () => t("As in Teams: a change made there shows here, and one made here goes there.");
// this computer's copy of them, as Teams has them: the look ones, and the
// notifications' that Rust (alerts.rs) applies
const TEAMS_PREFS = { notify_preview: "notifyPreview", mute_all: "teamsMute", urgent: "teamsUrgent", sounds: "teamsSounds", in_meetings: "teamsInMeetings", last_read: "teamsLastRead" };
const TEAMS_CHOICES = { mentions: "teamsMentions", reactions: "teamsReactions" };
function adoptTeams(s) {
  teamsKnown = s;
  PREF.set("previews", s.previews ? "1" : "0");
  PREF.set("density", s.compact ? "compact" : "comfy");
  for (const [k, p] of Object.entries(TEAMS_PREFS)) if (k in s) PREF.set(p, s[k] ? "1" : "0");
  for (const [k, p] of Object.entries(TEAMS_CHOICES)) if (k in s) PREF.set(p, s[k]);
  // Teams' chat messages on or off: our "all" or "only @mentions"
  if ("chat" in s) PREF.set("notify", s.chat ? "all" : "mentions");
  applyLook();
  sendNotifyPrefs();
}
function readTeams() {
  return invoke("teams_settings").then(adoptTeams, () => null);
}
// a change: here at once, then in Teams; put back if Teams refuses
function setTeams(key, on) {
  const was = { ...(teamsKnown || {}) };
  if (key === "previews") PREF.set("previews", on ? "1" : "0");
  if (key === "compact") PREF.set("density", on ? "compact" : "comfy");
  if (TEAMS_PREFS[key]) PREF.set(TEAMS_PREFS[key], on ? "1" : "0");
  if (key === "chat") PREF.set("notify", on ? "all" : "mentions");
  applyLook();
  sendNotifyPrefs();
  return invoke("teams_set", { key, on }).then(
    () => (teamsKnown = { ...was, [key]: on }),
    (e) => {
      toast(t("Teams did not take it: {0}", [String(e).replace(/^[^:]+: /, "")]));
      if (teamsKnown) adoptTeams(was);
      if (document.querySelector(".settings-page")) openSettings("chats");
    },
  );
}
// one kind's notifications, a choice of three; as setTeams, put back if Teams refuses
function teamsPick(label, key) {
  const items = [["banner", t("Notification and Activity")], ["feed", t("Only in the Activity")], ["off", t("Turned off")]];
  const now = teamsKnown?.[key] || PREF.get(TEAMS_CHOICES[key], key === "reactions" ? "feed" : "banner");
  const row = pickRow(label, null, items, now, (v) => {
    const was = { ...(teamsKnown || {}) };
    PREF.set(TEAMS_CHOICES[key], v);
    sendNotifyPrefs();
    invoke("teams_choose", { key, choice: v }).then(
      () => (teamsKnown = { ...was, [key]: v }),
      (e) => {
        toast(t("Teams did not take it: {0}", [String(e).replace(/^[^:]+: /, "")]));
        if (teamsKnown) adoptTeams(was);
        if (document.querySelector(".settings-page")) openSettings("chats");
      },
    );
  });
  const sel = row.querySelector("select");
  if (!teamsKnown) {
    sel.disabled = true;
    readTeams().then(() => {
      sel.disabled = false;
      if (teamsKnown?.[key]) sel.value = teamsKnown[key];
    });
  }
  return row;
}

// a switch for one Teams keeps; off until Teams answers
function teamsToggle(label, hint, key) {
  const row = toggle(label, hint, !!teamsKnown?.[key], (on) => setTeams(key, on));
  const sw = row.querySelector("input");
  if (!teamsKnown) {
    sw.disabled = true;
    readTeams().then(() => {
      sw.disabled = false;
      sw.checked = !!teamsKnown?.[key];
      row.querySelector(".set-state").textContent = sw.checked ? t("On") : t("Off");
    });
  }
  return row;
}
setTimeout(readTeams, 3000);

// ---- Outlook's own settings: read from Outlook and shown as they are
// there; how mail is read, the calendar's options and the categories are
// also changed from here, in Outlook (docs/settings-sync.md). Read once a
// minute at most; a change made here is kept in that copy.
let outlookRead = null;
function outlookSettings() {
  if (!outlookRead || Date.now() - outlookRead.at > 60e3) outlookRead = { at: Date.now(), got: invoke("outlook_settings").catch(() => null) };
  return outlookRead.got;
}

// Outlook's category colours, preset 0–24
const CATEGORY_COLORS = ["#e74856", "#f7630c", "#c19c00", "#fce100", "#16c60c", "#00b7c3", "#7a7574", "#0078d4", "#8764b8", "#c239b3", "#7e8c9a", "#4c5b6b", "#a19f9d", "#605e5c", "#3b3a39", "#a4262c", "#ca5010", "#8e562e", "#986f0b", "#0b6a0b", "#038387", "#5c7e10", "#004e8c", "#5c2e91", "#881798"];

// a setting picked from a list: [[value, label]]; one Outlook has that
// the list lacks is added as it is
function pickRow(label, hint, items, now, change) {
  const row = el("div", "set-toggle set-pick");
  const txt = el("span");
  txt.appendChild(el("span", null, label));
  if (hint) txt.appendChild(el("span", "hint", hint));
  const pick = el("select", "field");
  if (!items.some(([v]) => v === now)) items = [[now, String(now)], ...items];
  for (const [v, l] of items) pick.appendChild(Object.assign(el("option", null, l), { value: String(v), selected: v === now }));
  pick.addEventListener("change", () => change(items.find(([v]) => String(v) === pick.value)[0]));
  row.append(txt, pick);
  return row;
}

const plainOf = (html) => new DOMParser().parseFromString(html || "", "text/html").body.textContent.replace(/\s+/g, " ").trim();

// a block filled once Outlook answers; `draw(s, redraw)` gives its groups
function fromOutlook(draw) {
  const box = el("div", "set-outlook");
  const fill = () =>
    outlookSettings().then((s) => {
      if (!s) return box.replaceChildren(el("p", "hint", t("Outlook did not answer; try again in a moment.")));
      box.replaceChildren(...draw(s, fill));
    });
  box.appendChild(el("p", "hint", t("Reading your settings from Outlook…")));
  fill();
  return box;
}

// saves `changes` of `s[part]` in Outlook; kept in the copy read when it
// took them, put back as Outlook has them when it did not
function saveOutlook(s, part, changes, redraw) {
  return invoke("outlook_set", { part, changes }).then(
    () => {
      Object.assign(s[part], changes);
      toast(t("Saved in Outlook"));
      redraw();
    },
    (e) => {
      toast(t("Outlook did not take it: {0}", [String(e).replace(/^[^:]+: (\d+ )?/, "")]));
      redraw();
    },
  );
}

const OUTLOOK_HINT = () => t("As they are in Outlook: a change made there shows here, and one made here goes there.");
const missing = () => el("p", "hint", t("Outlook did not give this one."));

// your categories: a click on one changes its colour or deletes it; the
// last chip makes a new one
function categoryGroup(s, redraw) {
  const cats = el("div", "set-cats");
  const edit = el("div", "cat-edit");
  edit.hidden = true;
  const close = () => {
    edit.hidden = true;
    cats.querySelectorAll(".set-cat.on").forEach((c) => c.classList.remove("on"));
  };
  // colours to pick from; `pick(i)` with -1 for none
  const swatches = (now, pick) => {
    const box = el("div", "cat-colors");
    [-1, ...CATEGORY_COLORS.keys()].forEach((i) => {
      const b = el("button", "cat-color" + (i === now ? " on" : ""));
      b.type = "button";
      b.title = i < 0 ? t("No colour") : "";
      b.style.setProperty("--cat", i < 0 ? "transparent" : CATEGORY_COLORS[i]);
      b.addEventListener("click", () => pick(i));
      box.appendChild(b);
    });
    return box;
  };
  const failed = (e) => toast(t("Outlook did not take it: {0}", [String(e).replace(/^[^:]+: (\d+ )?/, "")]));
  const open = (chip, draw) => {
    close();
    chip.classList.add("on");
    edit.replaceChildren(...draw());
    edit.hidden = false;
  };
  for (const c of s.categories) {
    const chip = el("button", "set-cat", c.name);
    chip.type = "button";
    chip.style.setProperty("--cat", CATEGORY_COLORS[c.color] || "transparent");
    chip.addEventListener("click", () =>
      chip.classList.contains("on")
        ? close()
        : open(chip, () => {
            const del = el("button", "btn", t("Delete"));
            del.addEventListener("click", () =>
              confirmDialog(t("Delete the category “{0}”? Mail that has it keeps it.", [c.name]), t("Delete"), () =>
                invoke("outlook_category", { act: "delete", id: c.id }).then(() => {
                  s.categories = s.categories.filter((x) => x !== c);
                  toast(t("Saved in Outlook"));
                  redraw();
                }, failed),
              ),
            );
            return [
              el("p", "hint", t("Colour of “{0}”", [c.name])),
              swatches(c.color, (i) =>
                invoke("outlook_category", { act: "color", id: c.id, color: i }).then(() => {
                  c.color = i;
                  toast(t("Saved in Outlook"));
                  redraw();
                }, failed),
              ),
              del,
            ];
          }),
    );
    cats.appendChild(chip);
  }
  const add = el("button", "set-cat set-cat-new", "+ " + t("New category"));
  add.type = "button";
  add.addEventListener("click", () =>
    add.classList.contains("on")
      ? close()
      : open(add, () => {
          let color = 7;
          const name = el("input", "field");
          name.placeholder = t("Name");
          const colors = el("div");
          const paint = () => colors.replaceChildren(swatches(color, (i) => ((color = i), paint())));
          paint();
          const make = el("button", "btn primary", t("Create"));
          const go = () => {
            const n = name.value.trim();
            if (!n) return name.focus();
            if (s.categories.some((x) => x.name.toLowerCase() === n.toLowerCase())) return toast(t("You already have this one."));
            make.disabled = true;
            invoke("outlook_category", { act: "add", name: n, color }).then((id) => {
              s.categories.push({ id, name: n, color });
              toast(t("Saved in Outlook"));
              redraw();
            }, (e) => ((make.disabled = false), failed(e)));
          };
          make.addEventListener("click", go);
          name.addEventListener("keydown", (e) => e.key === "Enter" && go());
          setTimeout(() => name.focus());
          return [name, colors, el("p", "hint", t("A category keeps the name it is made with.")), make];
        }),
  );
  cats.appendChild(add);
  return group(t("Categories"), t("Click one to change its colour or delete it."), cats, edit);
}

// text typed in a box, as the HTML Outlook keeps
const htmlOf = (text) => text.split("\n").map((l) => l.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")).join("<br>");
// a time as a datetime-local input takes it, and back
const localOf = (ms) => new Date(ms - new Date(ms).getTimezoneOffset() * 6e4).toISOString().slice(0, 16);

// automatic replies: when, to whom, what they say; saved with a button,
// since these go out to other people
function autoReplyGroup(s, redraw) {
  const a = s.auto_reply;
  if (!a) return group(t("Automatic replies"), null, missing());
  let state = a.state;
  const tomorrow = new Date();
  tomorrow.setDate(tomorrow.getDate() + 1);
  tomorrow.setHours(8, 0, 0, 0);
  const start = el("input", "field");
  start.type = "datetime-local";
  start.value = localOf(a.state === "scheduled" && a.start_ms ? a.start_ms : +tomorrow);
  const end = el("input", "field");
  end.type = "datetime-local";
  end.value = localOf(a.state === "scheduled" && a.end_ms ? a.end_ms : +tomorrow + 10 * 3600e3);
  const period = el("div", "oof-when");
  period.append(el("span", "hint", t("From")), start, el("span", "hint", t("to")), end);
  let outside = a.outside;
  const audience = pickRow(t("Outside your organization"), null, [["none", t("Nobody")], ["contacts", t("Only your contacts")], ["all", t("Everyone")]], a.outside, (v) => {
    outside = v;
    paint();
  });
  const box = (label, html) => {
    const area = el("textarea", "field oof-text");
    area.rows = 3;
    area.value = plainOf(html.replace(/<br\s*\/?>|<\/p>|<\/div>/gi, "$&\n")).replace(/\n /g, "\n");
    const wrap = el("label", "oof-box");
    wrap.append(el("span", "hint", label), area);
    return [wrap, area];
  };
  const [inBox, inside] = box(t("Message inside your organization"), a.inside_html);
  const [outBox, outsideText] = box(t("Message outside it"), a.outside_html);
  const [insideText0, outsideText0] = [inside.value, outsideText.value];
  const save = el("button", "btn primary", t("Save in Outlook"));
  const body = el("div", "oof-body");
  body.append(period, audience, inBox, outBox, save);
  const paint = () => {
    period.hidden = state !== "scheduled";
    outBox.hidden = outside === "none";
    body.classList.toggle("off", state === "off");
  };
  const pick = choices("oof", [
    ["off", t("Don't send them")],
    ["on", t("On, until you turn them off")],
    ["scheduled", t("Only during a period")],
  ], state, (v) => {
    state = v;
    paint();
  });
  save.addEventListener("click", () => {
    const changes = { state, outside };
    if (state === "scheduled") {
      const [from, to] = [new Date(start.value).getTime(), new Date(end.value).getTime()];
      if (!(from < to)) return toast(t("The replies have to end after they start."));
      Object.assign(changes, { start_ms: from, end_ms: to });
    }
    if (inside.value !== insideText0) changes.inside_html = htmlOf(inside.value);
    if (outsideText.value !== outsideText0) changes.outside_html = htmlOf(outsideText.value);
    if (state !== "off" && !inside.value.trim()) return toast(t("Write the message first."));
    save.disabled = true;
    saveOutlook(s, "auto_reply", changes, redraw);
  });
  paint();
  return group(t("Automatic replies"), OUTLOOK_HINT(), pick, body);
}

// your rules, in the order Outlook runs them: on or off, up or down, out
function rulesGroup(s, redraw) {
  if (!s.rules) return group(t("Rules"), null, missing());
  const failed = (e) => {
    toast(t("Outlook did not take it: {0}", [String(e).replace(/^[^:]+: (\d+ )?/, "")]));
    outlookRead = null;
    redraw();
  };
  // a move or a delete renumbers the others: read them again
  const reread = () => {
    outlookRead = null;
    toast(t("Saved in Outlook"));
    redraw();
  };
  const list = el("div", "set-rules");
  s.rules.forEach((r, i) => {
    const row = el("div", "set-toggle set-rule" + (r.enabled ? "" : " off"));
    const txt = el("span");
    txt.appendChild(el("span", null, r.name));
    if (r.description) {
      const d = el("span", "hint set-rule-what", r.description);
      d.title = r.description;
      txt.appendChild(d);
    }
    const tools = el("div", "set-rule-tools");
    const tool = (name, label, cls, act) => {
      const b = el("button", "icon-btn " + cls);
      b.type = "button";
      b.title = label;
      b.setAttribute("aria-label", label);
      b.appendChild(icon(name));
      b.addEventListener("click", act);
      tools.appendChild(b);
      return b;
    };
    tool("caret-down", t("Move up"), "up", () => invoke("outlook_rule", { act: "move", id: r.id, priority: s.rules[i - 1].priority }).then(reread, failed)).disabled = i === 0;
    tool("caret-down", t("Move down"), "", () => invoke("outlook_rule", { act: "move", id: r.id, priority: s.rules[i + 1].priority }).then(reread, failed)).disabled = i === s.rules.length - 1;
    tool("trash", t("Delete"), "", () =>
      confirmDialog(t("Delete the rule “{0}”?", [r.name]), t("Delete"), () => invoke("outlook_rule", { act: "delete", id: r.id }).then(reread, failed)));
    const sw = el("input", "switch");
    sw.type = "checkbox";
    sw.checked = r.enabled;
    sw.title = r.enabled ? t("On") : t("Off");
    sw.addEventListener("change", () =>
      invoke("outlook_rule", { act: sw.checked ? "on" : "off", id: r.id }).then(() => {
        r.enabled = sw.checked;
        toast(t("Saved in Outlook"));
        redraw();
      }, failed));
    row.append(txt, tools, sw);
    list.appendChild(row);
  });
  const add = el("button", "set-cat set-cat-new", "+ " + t("New rule"));
  add.type = "button";
  const form = el("div");
  add.addEventListener("click", () => {
    if (form.firstChild) return form.replaceChildren(), add.classList.remove("on");
    add.classList.add("on");
    form.replaceChildren(newRuleForm(s, reread, failed));
  });
  return group(t("Rules"), s.rules.length ? t("In the order Outlook runs them.") : t("You have none."), list, add, form);
}

// "+ New rule": a sender and/or words, then what to do; forwarding stays Outlook's
function newRuleForm(s, done, failed) {
  const box = el("div", "cat-edit rule-new");
  const field = (ph) => Object.assign(el("input", "field"), { placeholder: ph || "" });
  const line = (label, ctl) => {
    const l = el("label", "rule-line");
    l.append(el("span", null, label), ctl);
    return l;
  };
  const check = (label) => {
    const l = el("label", "rule-check");
    const c = Object.assign(el("input"), { type: "checkbox" });
    l.append(c, el("span", null, label));
    return [l, c];
  };
  const select = (first, items) => {
    const sel = el("select", "field");
    sel.appendChild(Object.assign(el("option", null, first), { value: "" }));
    for (const [v, l] of items) sel.appendChild(Object.assign(el("option", null, l), { value: v }));
    return sel;
  };
  const name = field(t("Name"));
  const from = field("ana@example.com, bia@example.com");
  const subject = field(t("words, separated by commas"));
  const words = field(t("words, separated by commas"));
  const folder = select(t("Don't move"), []);
  invoke("mail_folders").then((fs) => {
    for (const f of fs) folder.appendChild(Object.assign(el("option", null, "\u00a0\u00a0".repeat(f.depth || 0) + f.name), { value: f.id }));
  }, () => {});
  const category = select(t("None"), (s.categories || []).map((c) => [c.name, c.name]));
  const [readRow, read] = check(t("Mark as read"));
  const [delRow, del] = check(t("Delete it"));
  const [stopRow, stop] = check(t("Don't run the rules after this one"));
  del.addEventListener("change", () => (folder.disabled = del.checked));
  const split = (v) => v.split(/[,;]/).map((x) => x.trim()).filter(Boolean);
  const make = el("button", "btn primary", t("Create rule"));
  make.addEventListener("click", () => {
    const rule = {
      name: name.value.trim(),
      from: split(from.value),
      subject: split(subject.value),
      words: split(words.value),
      folder: folder.value && !del.checked ? [folder.value, folder.selectedOptions[0].textContent.trim()] : null,
      read: read.checked,
      category: category.value || null,
      delete: del.checked,
      stop: stop.checked,
    };
    if (!rule.name) return name.focus();
    if (!rule.from.length && !rule.subject.length && !rule.words.length) return toast(t("Say which messages: a sender or words."));
    if (!rule.folder && !rule.read && !rule.category && !rule.delete) return toast(t("Say what to do with them."));
    make.disabled = true;
    invoke("outlook_new_rule", { rule }).then(done, (e) => ((make.disabled = false), failed(e)));
  });
  setTimeout(() => name.focus());
  box.append(
    name,
    el("h4", null, t("When a message")),
    line(t("is from"), from),
    line(t("has in the subject"), subject),
    line(t("has in the subject or body"), words),
    el("p", "hint", t("With more than one, all of them must hold.")),
    el("h4", null, t("Then")),
    line(t("Move to"), folder),
    line(t("Categorize"), category),
    readRow,
    delRow,
    stopRow,
    el("p", "hint", t("It comes first and on, as Outlook makes them.")),
    make,
  );
  return box;
}

// the junk filter and its two lists, each opened to add or take out
function junkGroup(s, redraw) {
  const j = s.junk;
  if (!j) return group(t("Junk e-mail"), null, missing());
  const save = (changes) => saveOutlook(s, "junk", changes, redraw);
  const listOf = (key, label, hint) => {
    const box = el("details", "set-list");
    box.open = !!listOf.open?.[key];
    box.addEventListener("toggle", () => ((listOf.open ||= {})[key] = box.open));
    const sum = el("summary", "set-toggle");
    const txt = el("span");
    txt.appendChild(el("span", null, label));
    txt.appendChild(el("span", "hint", hint));
    sum.append(txt, el("span", "set-state", String(j[key].length)));
    box.appendChild(sum);
    const items = el("div", "set-list-items");
    for (const a of j[key]) {
      const it = el("div", "set-list-item");
      const x = el("button", "icon-btn");
      x.type = "button";
      x.title = t("Take out");
      x.appendChild(icon("x"));
      x.addEventListener("click", () => save({ [key]: j[key].filter((b) => b !== a) }));
      it.append(el("span", null, a), x);
      items.appendChild(it);
    }
    const add = el("form", "set-list-add");
    const input = el("input", "field");
    input.placeholder = t("name@example.com or example.com");
    const go = el("button", "btn", t("Add"));
    add.append(input, go);
    add.addEventListener("submit", (e) => {
      e.preventDefault();
      const v = input.value.trim();
      if (!v) return;
      if (/\s/.test(v) || !/[.@]/.test(v)) return toast(t("Not an address or domain."));
      if (j[key].some((b) => b.toLowerCase() === v.toLowerCase())) return toast(t("It is already there."));
      save({ [key]: [...j[key], v] });
    });
    box.append(items, add);
    return box;
  };
  return group(t("Junk e-mail"), null,
    toggle(t("Junk filter"), t("Outlook moves what looks like junk to the Junk folder"), j.enabled, (on) => save({ enabled: on })),
    toggle(t("Only trust your lists"), t("Mail from anyone not in your safe senders goes to junk"), j.trusted_only, (on) => save({ trusted_only: on })),
    toggle(t("Trust your contacts"), null, j.contacts_trusted, (on) => save({ contacts_trusted: on })),
    listOf("safe_senders", t("Safe senders and domains"), t("Never sent to junk")),
    listOf("blocked_senders", t("Blocked senders and domains"), t("Always sent to junk")));
}

function outlookMailGroups(s, redraw) {
  const m = s.mail;
  const save = (changes) => saveOutlook(s, "mail", changes, redraw);
  const secs = (n) => t("{0} s", [n]);
  const reading = m
    ? [
        pickRow(t("Mark as read"), null, [
          ["shown:0", t("As soon as it opens")],
          ...[5, 10, 30].map((n) => [`shown:${n}`, t("After {0} s open", [n])]),
          ["selection", t("When you move on to another")],
          ["never", t("Never by itself")],
        ], m.mark_read === "shown" ? `shown:${m.mark_read_secs}` : m.mark_read, (v) => {
          const [how, n] = v.split(":");
          save(how === "shown" ? { mark_read: how, mark_read_secs: Number(n) } : { mark_read: how });
        }),
        pickRow(t("Read receipts asked of you"), null, [["always", t("Always send")], ["never", t("Never send")], ["ask", t("Ask each time")]], m.read_receipts, (v) => save({ read_receipts: v })),
        pickRow(t("Conversations"), null, [[true, t("Newest on top")], [false, t("Oldest on top")]], m.newest_on_top, (v) => save({ newest_on_top: v })),
        pickRow(t("After moving or deleting"), null, [["next", t("Open the next")], ["previous", t("Open the previous")], ["list", t("Back to the list")]], m.after_move, (v) => save({ after_move: v })),
        toggle(t("Focused Inbox"), null, m.focused_inbox, (on) => save({ focused_inbox: on })),
        pickRow(t("Undo send"), t("How long a sent e-mail waits, so you can take it back"), [[0, t("Off")], [5, secs(5)], [10, secs(10)]], m.undo_send_secs, (v) => save({ undo_send_secs: v })),
      ]
    : [missing()];
  return [
    group(t("Reading"), OUTLOOK_HINT(), ...reading),
    s.categories ? categoryGroup(s, redraw) : group(t("Categories"), null, missing()),
    autoReplyGroup(s, redraw),
    rulesGroup(s, redraw),
    junkGroup(s, redraw),
  ];
}

function outlookAgendaGroups(s, redraw) {
  const c = s.calendar;
  if (!c) return [group(t("In Outlook"), OUTLOOK_HINT(), missing())];
  const save = (changes) => saveOutlook(s, "calendar", changes, redraw);
  const hhmm = (min) => (min >= 1440 ? "24:00" : dateText(new Date(2000, 0, 1, Math.floor(min / 60), min % 60), { hour: HOUR, minute: "2-digit" }));
  const day = (i, shape) => dateText(new Date(2000, 0, 2 + i), { weekday: shape });
  const mins = (n) => (n >= 1440 && n % 1440 === 0 ? t("{0} d", [n / 1440]) : n >= 60 && n % 60 === 0 ? t("{0} h", [n / 60]) : t("{0} min", [n]));
  // working hours: from, to, and the days (Sunday first, as Outlook counts)
  const hours = el("div", "set-toggle set-pick set-hours");
  const label = el("span");
  label.appendChild(el("span", null, t("Working hours")));
  label.appendChild(el("span", "hint", t("Others see you free or busy by these")));
  const half = [...Array(49).keys()].map((i) => [i * 30, hhmm(i * 30)]);
  const time = (now, change) => {
    const p = el("select", "field");
    for (const [v, l] of half.some(([v]) => v === now) ? half : [[now, hhmm(now)], ...half]) p.appendChild(Object.assign(el("option", null, l), { value: v, selected: v === now }));
    p.addEventListener("change", () => change(Number(p.value)));
    return p;
  };
  const from = time(c.work_start, (v) => (v < c.work_end ? save({ work_start: v }) : (toast(t("The day has to end after it starts.")), redraw())));
  const to = time(c.work_end, (v) => (v > c.work_start ? save({ work_end: v }) : (toast(t("The day has to end after it starts.")), redraw())));
  const days = el("div", "set-days");
  for (let k = 0; k < 7; k++) {
    const i = (c.week_start + k) % 7;
    const b = el("button", "set-day" + (c.work_days & (1 << i) ? " on" : ""), day(i, "narrow"));
    b.type = "button";
    b.title = day(i, "long");
    b.addEventListener("click", () => {
      const next = c.work_days ^ (1 << i);
      next ? save({ work_days: next }) : toast(t("Keep at least one day."));
    });
    days.appendChild(b);
  }
  const when = el("div", "set-hours-when");
  when.append(from, el("span", "hint", "–"), to);
  const right = el("div", "set-hours-right");
  right.append(when, days);
  hours.append(label, right);
  return [
    group(t("In Outlook"), OUTLOOK_HINT(),
      pickRow(t("Meetings last"), null, [15, 30, 45, 60, 90, 120].map((n) => [n, mins(n)]), c.meeting_minutes, (v) => save({ meeting_minutes: v })),
      pickRow(t("Reminder"), null, [["off", t("Off")], [0, t("When it starts")], ...[5, 10, 15, 30, 60, 120, 1440, 10080].map((n) => [n, t("{0} before", [mins(n)])])],
        c.reminders ? c.reminder_minutes : "off", (v) => save(v === "off" ? { reminders: false } : { reminders: true, reminder_minutes: v })),
      toggle(t("Teams meeting in every event"), null, c.online_meeting_always, (on) => save({ online_meeting_always: on })),
      hours,
      pickRow(t("Week starts on"), null, [0, 1, 2, 3, 4, 5, 6].map((i) => [i, day(i, "long")]), c.week_start, (v) => save({ week_start: v })),
      toggle(t("Week numbers"), null, c.show_week_numbers, (on) => save({ show_week_numbers: on })),
      toggle(t("Events from e-mail"), t("Flights, hotels and bookings Outlook finds in your mail"), c.events_from_email, (on) => save({ events_from_email: on }))),
    group(t("Invitations"), OUTLOOK_HINT(),
      toggle(t("Delete invitations once answered"), t("From the inbox: the event stays in the calendar"), c.delete_answered, (on) => save({ delete_answered: on })),
      toggle(t("Decline invitations that clash"), t("When you are already busy at that time"), c.decline_when_busy, (on) => save({ decline_when_busy: on })),
      toggle(t("Keep declined events"), t("In the calendar, marked as declined"), c.keep_declined, (on) => save({ keep_declined: on }))),
  ];
}
