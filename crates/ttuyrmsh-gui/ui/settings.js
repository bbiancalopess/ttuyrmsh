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
    const size = storeSize;
    const KINDS = { chats: t("Chats"), mail: t("E-mail"), calendar: t("Calendar"), other: t("Other"), free: t("Dropped, to give back") };
    const bar = el("div", "store-bar");
    const legend = el("div", "store-legend");
    const total = el("p", "store-total", t("Loading…"));
    const browser = el("div", "acct-list");
    const chatBox = el("div", "store-kind");
    const mailBox = el("div", "store-kind");
    const history = el("div");
    let keep = null;
    const draw = async () => {
      let s;
      try {
        s = await invoke("storage");
      } catch (e) {
        return (total.textContent = t("Couldn't read them: {0}", { 0: e }));
      }
      keep = s.keep;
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
      chatBox.replaceChildren(storeKind("chats", s.chats, keep, (c) => save(c), keep.history));
      mailBox.replaceChildren(storeKind("mail", s.mail, keep, (c) => save(c)));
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
      if ("mail_days" in change && typeof loadFolders === "function") loadFolders();
      draw();
    };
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
      group(t("Chats"), t("Older messages leave this computer; scrolling a chat back to them reads them from Teams again. Your notes and saved messages stay."), chatBox, history),
      group(t("E-mail"), t("Older e-mails leave this computer and its list; they stay in Outlook."), mailBox),
    ];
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
