// Settings, as Teams' (Settings and more > Settings): a page with its
// sections on the left. What applies here: language, the calendar pane,
// theme, chat density and zoom, notifications, the keyboard shortcuts, and
// about. Kept in localStorage; notifications go to Rust (alerts.rs).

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

const SECTIONS = [
  ["general", "gear-six", t("General")],
  ["look", "paint-brush", t("Appearance and accessibility")],
  ["notify", "bell", t("Notifications and activity")],
  ["keys", "keyboard", t("Keyboard shortcuts")],
  ["accounts", "identification-card", t("Accounts")],
  ["storage", "database", t("Storage")],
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

// a theme as a small picture of the page
function themeCard(v, label) {
  const b = el("button", "theme-card" + (THEME === v ? " on" : ""));
  const pic = el("div", "theme-pic " + v);
  pic.append(el("span", "tp-r"), el("span", "tp-l"), el("span", "tp-c"));
  b.append(pic, el("span", null, label));
  b.addEventListener("click", () => {
    THEME = v;
    PREF.set("theme", v);
    applyTheme();
    for (const c of b.parentElement.children) c.classList.toggle("on", c === b);
  });
  return b;
}

const SECTION_BODY = {
  general: () => [
    group(t("Language"), t("The app's language; dates follow it. Messages are not translated."),
      choices("lang", Object.entries(LANGS).map(([k, n]) => [k, n]), LANG, (v) => {
        PREF.set("lang", v);
        location.reload();
      })),
    group(t("Chat list"), null,
      toggle(t("Show message previews"), t("The last message under each chat's name"), PREF.get("previews", "0") === "1", (on) => {
        PREF.set("previews", on ? "1" : "0");
        applyLook();
      })),
    group(t("Calendar"), null,
      toggle(t("Show the calendar on the right"), t("Your agenda from Outlook, next to the chat"), agenda.open, (on) => setAgenda(on))),
  ],
  look: () => {
    const themes = el("div", "theme-cards");
    themes.append(themeCard("light", t("Light")), themeCard("dark", t("Dark")), themeCard("system", t("Follow the system")));
    const zoom = el("select", "field");
    for (const z of ZOOMS) zoom.appendChild(Object.assign(el("option", null, Math.round(Number(z) * 100) + "%"), { value: z, selected: z === PREF.get("zoom", "1") }));
    zoom.addEventListener("change", () => {
      PREF.set("zoom", zoom.value);
      applyLook();
    });
    return [
      group(t("Theme"), null, themes),
      group(t("Chat density"), null, choices("density", [
        ["comfy", t("Comfy"), t("More space between messages")],
        ["compact", t("Compact"), t("More messages on the screen")],
      ], PREF.get("density", "comfy"), (v) => {
        PREF.set("density", v);
        applyLook();
      })),
      group(t("Zoom"), t("Also Ctrl+= and Ctrl+-; Ctrl+0 goes back to 100%."), zoom),
    ];
  },
  notify: () => {
    const set = (k) => (v) => {
      PREF.set(k, v);
      sendNotifyPrefs();
    };
    return [
      group(t("Chat messages"), t("Desktop notifications, when the chat isn't the one in front of you. Muted chats only notify @mentions."),
        choices("notify", [
          ["all", t("All messages")],
          ["mentions", t("Only @mentions and calls")],
          ["off", t("Off")],
        ], PREF.get("notify", "all"), set("notify")),
        toggle(t("Show message preview"), t("The text of the message in the notification"), PREF.get("notifyPreview", "1") === "1", (on) => set("notifyPreview")(on ? "1" : "0"))),
      group(t("Meetings"), null,
        toggle(t("Meeting reminders"), t("At the reminder time Outlook has for each meeting"), PREF.get("notifyMeetings", "1") === "1", (on) => set("notifyMeetings")(on ? "1" : "0"))),
      group(t("Do not disturb"), t("With your status on Do not disturb, Presenting or Focusing, only @mentions notify, as in Teams."), el("span")),
    ];
  },
  keys: () => {
    const rows = [
      ["Ctrl+E", t("Search")], ["Ctrl+F", t("Search in this chat")], ["Ctrl+N", t("New chat")],
      ["Alt+↑ / Alt+↓", t("Previous or next chat")], ["Ctrl+Alt+G", t("Go to a chat")],
      ["Enter", t("Send")], ["Shift+Enter", t("New line")], ["↑", t("Edit your last message")],
      ["Ctrl+B / I / U", t("Bold, italic, underline")], ["Esc", t("Close, or cancel the reply")],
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
  // every service the app reaches, each with its accounts (tokens, as many
  // as you have) and a switch to turn what it adds on or off
  accounts: () => {
    const jira = el("div", "acct-list");
    const github = el("div", "acct-list");
    const claude = el("div", "acct-list");
    const line = (ic, label, detail, remove) => {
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
          draw();
          if (typeof loadWork === "function") loadWork();
        }));
        row.appendChild(x);
      }
      return row;
    };
    const draw = async () => {
      const acc = await invoke("work_accounts").catch(() => ({ jira: [], github: [], claude_key: false, claude_found: false }));
      jira.replaceChildren(...acc.jira.map((a) => line("kanban", a.email, a.site.replace(/^https?:\/\//, ""), () => invoke("work_remove_jira", { key: a.key }))));
      if (!acc.jira.length) jira.appendChild(el("p", "hint", t("No Jira account yet.")));
      github.replaceChildren(...acc.github.map((a) => line("github-logo", a.login, a.from === "gh" ? t("no token: the gh program's login") : t("token"), a.from === "token" ? () => invoke("work_remove_github", { login: a.login }) : null)));
      if (!acc.github.length) github.appendChild(el("p", "hint", t("No GitHub account yet.")));
      claude.replaceChildren(acc.claude_key
        ? line("sparkle", t("Anthropic API key"), t("set"), () => invoke("work_set_claude", { key: "" }))
        : el("p", "hint", acc.claude_found ? t("No API key: Claude runs with the claude program's own login.") : t("No API key, and the claude program isn't installed: Claude's features won't answer.")));
    };
    draw();
    const add = (label, run) => {
      const b = el("button", "btn", label);
      b.addEventListener("click", () => run(draw));
      return b;
    };
    // a service's switch: what it adds comes and goes at once
    const feature = (f, label, hint, after) => toggle(label, hint, featureOn(f), (on) => {
      localStorage.setItem("feature:" + f, on ? "1" : "0");
      document.body.classList.toggle("no-claude", !featureOn("claude"));
      drawChats();
      if (typeof drawTasks === "function") drawTasks();
      if (after) after(on);
    });
    // Teams: the account you signed in with (its sign-out is on your picture's menu)
    const me = el("div", "acct-list");
    me.appendChild(line("microsoft-teams-logo", window.__TTUYRMSH_MYNAME__ || "", [(typeof myCard !== "undefined" && myCard && myCard.email) || "", (typeof myCard !== "undefined" && myCard && myCard.company) || ""].filter(Boolean).join(" · ")));
    const view = el("button", "btn", t("View account"));
    view.addEventListener("click", () => invoke("open_url", { url: "https://myaccount.microsoft.com/" }).catch(() => {}));
    return [
      group(t("Microsoft Teams"), t("Chats, calls and the calendar. The sign-in is your Microsoft account's."), me, view),
      group(t("E-mail (Outlook)"), t("With the same Microsoft account."),
        feature("mail", t("Show e-mail"), t("Your Outlook folders and your saved e-mails, in a block of their own under the chats."), () => typeof loadMailSaved === "function" && loadMailSaved())),
      group(t("Jira"), t("Lists of issues from a JQL filter. One account per site and e-mail, each with an API token."),
        feature("jira", t("Show Jira lists")), jira, add(t("Add a Jira account"), addJiraAccount)),
      group(t("GitHub"), t("Lists of issues and pull requests from a filter. One token per account (the company's, your own…); without one, the gh program's login, if there is one."),
        feature("github", t("Show GitHub lists")), github, add(t("Add a GitHub account"), addGithubAccount)),
      group(t("Claude"), t("Summaries, rewrites and questions about messages and e-mails."),
        feature("claude", t("Show Claude's features")), claude, add(t("Set an API key"), addClaudeKey)),
    ];
  },
  // what this computer keeps, how long, and the room it takes
  storage: () => {
    const size = (n) => (n >= 1024 ** 3 ? `${(n / 1024 ** 3).toLocaleString(LANG, { maximumFractionDigits: 1 })} GB` : fileSize(n));
    const PERIODS = [[0, t("Everything")], [365, t("The last year")], [182, t("The last 6 months")], [91, t("The last 3 months")], [30, t("The last month")]];
    const KINDS = { chats: t("Chats"), mail: t("E-mail"), calendar: t("Calendar"), other: t("Other"), free: t("Dropped, to give back") };
    const bar = el("div", "store-bar");
    const legend = el("div", "store-legend");
    const total = el("p", "store-total", t("Loading…"));
    const browser = el("div", "acct-list");
    const chatPick = el("select", "field");
    const mailPick = el("select", "field");
    for (const pick of [chatPick, mailPick]) for (const [d, label] of PERIODS) pick.appendChild(Object.assign(el("option", null, label), { value: String(d) }));
    let keep = null;
    const history = el("div");
    const draw = async () => {
      let s;
      try {
        s = await invoke("storage");
      } catch (e) {
        return (total.textContent = t("Couldn't read them: {0}", { 0: e }));
      }
      keep = s.keep;
      chatPick.value = String(keep.chat_days);
      mailPick.value = String(keep.mail_days);
      history.replaceChildren(toggle(t("Read every chat's history in the background"), t("So that search finds old messages and chats open at once: a page every few seconds, while you don't type."), keep.history, (on) => save({ history: on })));
      const sum = s.parts.reduce((n, [, b]) => n + b, 0) || 1;
      total.textContent = t("The cache takes {0} on the disk.", { 0: size(s.file) });
      bar.replaceChildren(...s.parts.filter(([, b]) => b > 0).map(([k, b]) => Object.assign(el("span", "sb-" + k), { title: `${KINDS[k]}: ${size(b)}`, style: `flex: ${b / sum}` })));
      legend.replaceChildren(...s.parts.filter(([, b]) => b > 0).map(([k, b]) => {
        const it = el("span", "sl");
        it.append(el("i", "sb-" + k), el("span", null, KINDS[k]), el("b", null, size(b)));
        return it;
      }));
      const row = el("div", "acct-row");
      row.append(icon("globe"), el("span", "acct-name", t("The browser of the login")), el("span", "hint", t("{0}, of which {1} are Teams web's caches", { 0: size(s.browser), 1: size(s.browser_cache) })));
      if (s.browser_cache > 0) {
        const b = el("button", "btn small", t("Empty its caches"));
        b.title = t("You stay signed in: only Teams web's offline copy goes, and comes back when it opens there.");
        b.addEventListener("click", async () => {
          try {
            toast(t("Gave back {0}", { 0: size(await invoke("storage_clear_browser")) }));
          } catch (e) {
            toast(t("Couldn't: {0}", { 0: e }));
          }
          draw();
        });
        row.appendChild(b);
      }
      const pics = el("div", "acct-row");
      pics.append(icon("smiley"), el("span", "acct-name", t("People's photos and emoji")), el("span", "hint", size(s.pictures)));
      browser.replaceChildren(row, pics);
    };
    const save = async (change) => {
      if (!keep) return;
      keep = { ...keep, ...change };
      try {
        const p = await invoke("storage_keep", { keep });
        if (p.messages || p.mails) toast(t("Dropped {0} messages and {1} e-mails from this computer", { 0: p.messages.toLocaleString(LANG), 1: p.mails.toLocaleString(LANG) }));
      } catch (e) {
        toast(t("Couldn't: {0}", { 0: e }));
      }
      draw();
    };
    chatPick.addEventListener("change", () => save({ chat_days: Number(chatPick.value) }));
    mailPick.addEventListener("change", () => save({ mail_days: Number(mailPick.value) }));
    const compact = el("button", "btn", t("Give the room back to the disk"));
    compact.addEventListener("click", async () => {
      compact.disabled = true;
      try {
        toast(t("Gave back {0}", { 0: size(await invoke("storage_compact")) }));
      } catch (e) {
        toast(t("Couldn't: {0}", { 0: e }));
      }
      compact.disabled = false;
      draw();
    });
    draw();
    return [
      group(t("On this computer"), t("A copy of what you see, so the app opens at once and search works offline. Everything here can be read again from Microsoft's services."), total, bar, legend, compact, browser),
      group(t("Chats"), t("Older messages leave this computer; scrolling a chat back to them reads them from Teams again. Your notes and saved messages stay."),
        el("label", "set-field", t("Keep the messages of")), chatPick, history),
      group(t("E-mail"), t("Older e-mails leave this computer and its list; they stay in Outlook."),
        el("label", "set-field", t("Keep the e-mails of")), mailPick),
    ];
  },
  about: () => {
    const v = el("p", null, "…");
    invoke("about").then((a) => (v.textContent = t("Version {0}", { 0: a.version }))).catch(() => {});
    return [group("ttuyrmsh", t("A light Teams client: chats, calendar and people, from the same core as the terminal app."), v)];
  },
};

