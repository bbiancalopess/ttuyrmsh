"use strict";
// Lists of your own of Jira issues and GitHub issues and pull requests:
// "Tasks", at the calendar's foot, a section each, from a filter you paste
// (Jira's JQL, GitHub's issues filter, or the address of either's page).
// A row opens on the web.

let workLists = [];
// list id → { rows, page, error, busy, at }; the last rows kept for the next start
const workRows = new Map(Object.entries(JSON.parse(localStorage.getItem("workRows") || "{}")).map(([k, v]) => [k, { ...v, at: 0 }]));
// read again after this long, as a section is drawn
const WORK_STALE = 5 * 60e3;

async function loadWork() {
  if (!LIVE) return;
  try {
    workLists = await invoke("work_lists");
  } catch (e) {
    console.warn("work lists", e);
  }
  drawWork();
}

function keepWorkRows() {
  const out = {};
  for (const [id, v] of workRows) if (v.rows) out[id] = { rows: v.rows, page: v.page };
  localStorage.setItem("workRows", JSON.stringify(out));
}

async function readWork(id) {
  const had = workRows.get(id) || {};
  if (had.busy) return;
  workRows.set(id, { ...had, busy: true });
  try {
    const [rows, page] = await invoke("work_items", { id });
    workRows.set(id, { rows, page, at: Date.now() });
    keepWorkRows();
  } catch (e) {
    workRows.set(id, { ...had, busy: false, error: String(e), at: Date.now() });
  }
  drawWork();
}

// what the block leaves out (its funnel) and the words it looks for (its search)
const workView = { words: "", hide: JSON.parse(localStorage.getItem("tasksHide") || "{}") }; // hide: {jira, github, finished}
const workKeeps = (r) => {
  if (workView.hide.finished && ["done", "merged", "closed"].includes(r.state)) return false;
  const f = fold(workView.words.trim());
  return !f || [r.title, r.key, r.who, r.status].some((x) => x && fold(String(x)).includes(f));
};

function workSections() {
  if (!LIVE) return [];
  return workLists.filter((l) => featureOn(l.source) && !workView.hide[l.source]).map((l) => {
    const key = "work:" + l.id;
    return {
      key,
      name: l.name,
      inbox: true, // open at first
      list: l,
      head: (open) => {
        const head = el("li", "sec" + (open ? "" : " shut"));
        head.dataset.sec = key;
        head.appendChild(icon("caret-down"));
        // its own icon, else its service's mark
        head.appendChild(Object.assign(icon(icons[key] || (l.source === "jira" ? "kanban" : "github-logo")), { classList: icons[key] ? "ico own" : "ico svc" }));
        head.appendChild(el("span", "t", l.name));
        const more = el("button", "icon-btn more");
        more.title = t("More options");
        more.appendChild(icon("dots-three"));
        head.appendChild(more);
        const got = workRows.get(l.id);
        if (!open && got && got.rows && got.rows.length) head.appendChild(el("span", "count", got.rows.length >= 50 ? "50+" : String(got.rows.length)));
        return head;
      },
      rows: (ul) => {
        const got = workRows.get(l.id) || {};
        if (!got.busy && Date.now() - (got.at || 0) > WORK_STALE) setTimeout(() => readWork(l.id), 0);
        if (got.error) ul.appendChild(el("li", "nothing", t("Couldn't read this list: {0}", { 0: got.error })));
        if (!got.rows) {
          if (!got.error) ul.appendChild(el("li", "nothing", t("Loading…")));
          return;
        }
        const kept = got.rows.filter(workKeeps);
        if (!kept.length) ul.appendChild(el("li", "nothing", t("Nothing here")));
        for (const r of kept) ul.appendChild(workRow(r, l.source));
      },
    };
  });
}

// the lists under the calendar, each folding as a chat section does
function drawWork() {
  const lists = workSections();
  $("tasks").hidden = !workLists.some((l) => featureOn(l.source));
  $("tasks-funnel").classList.toggle("on", Object.values(workView.hide).some(Boolean));
  if (!lists.length) return $("work-list").replaceChildren(el("li", "nothing", t("Nothing here")));
  $("tasks").querySelector("h2").textContent = t("Tasks");
  const ul = $("work-list");
  const kept = ul.scrollTop;
  const frag = document.createDocumentFragment();
  for (const w of inOrder(lists.map((x) => ({ key: x.key, w: x })))) {
    const open = isOpenSec(w.key, true);
    frag.appendChild(w.w.head(open));
    if (!open) continue;
    const body = el("li", "secbody");
    body.dataset.sec = w.key;
    const rows = el("ul", "rows");
    rows.setAttribute("role", "group");
    w.w.rows(rows);
    body.appendChild(rows);
    frag.appendChild(body);
  }
  ul.replaceChildren(frag);
  ul.scrollTop = kept;
}

// the head's buttons: …, search, new list, filter
$("tasks-more").addEventListener("click", (e) => showMenu([
  { icon: "arrows-clockwise", label: t("Refresh"), act: () => workLists.forEach((l) => readWork(l.id)) },
], e.currentTarget));
$("tasks-find").addEventListener("click", () => {
  const box = $("tasks-filters");
  box.hidden = !box.hidden;
  $("tasks-find").classList.toggle("on", !box.hidden);
  if (box.hidden) {
    $("tasks-filter").value = "";
    workView.words = "";
  } else $("tasks-filter").focus();
  drawWork();
});
$("tasks-filter").addEventListener("input", () => {
  workView.words = $("tasks-filter").value;
  drawWork();
});
$("tasks-filter").addEventListener("keydown", (e) => e.key === "Escape" && $("tasks-find").click());
$("tasks-new").addEventListener("click", (e) => showMenu([
  featureOn("jira") && { icon: "kanban", label: t("New Jira list"), act: () => workListDialog("jira") },
  featureOn("github") && { icon: "github-logo", label: t("New GitHub list"), act: () => workListDialog("github") },
].filter(Boolean), e.currentTarget));
$("tasks-funnel").addEventListener("click", (e) => {
  const flip = (k) => () => {
    workView.hide[k] = !workView.hide[k];
    localStorage.setItem("tasksHide", JSON.stringify(workView.hide));
    drawWork();
  };
  filterMenu([
    { label: t("Jira"), on: !workView.hide.jira, act: flip("jira") },
    { label: t("GitHub"), on: !workView.hide.github, act: flip("github") },
    "-",
    { label: t("Only open"), on: !!workView.hide.finished, act: flip("finished") },
  ], e.currentTarget);
});

$("work-list").addEventListener("click", (e) => {
  const li = e.target.closest(".chat");
  if (li && li.work) return openWork(li.work);
  const sec = e.target.closest(".sec");
  if (!sec) return;
  const more = e.target.closest(".more");
  if (more) return workSectionMenu(sec.dataset.sec, more);
  toggleSec(sec.dataset.sec, true);
});
$("work-list").addEventListener("contextmenu", (e) => {
  const sec = e.target.closest(".sec");
  if (!sec) return;
  e.preventDefault();
  workSectionMenu(sec.dataset.sec, { x: e.clientX, y: e.clientY });
});
// its top line drags: more calendar or more tasks (double click: as it was)
{
  const h = localStorage.getItem("tasksHeight");
  if (h) $("agenda").style.setProperty("--tasks-h", h);
  const grip = $("tasks").querySelector(".tasks-grip");
  grip.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    const pane = $("agenda").getBoundingClientRect();
    const move = (ev) => $("agenda").style.setProperty("--tasks-h", Math.round(Math.min(pane.height - 160, Math.max(96, pane.bottom - ev.clientY))) + "px");
    addEventListener("pointermove", move);
    addEventListener("pointerup", () => {
      removeEventListener("pointermove", move);
      localStorage.setItem("tasksHeight", $("agenda").style.getPropertyValue("--tasks-h"));
    }, { once: true });
  });
  grip.addEventListener("dblclick", () => {
    $("agenda").style.removeProperty("--tasks-h");
    localStorage.removeItem("tasksHeight");
  });
}

// Jira's or GitHub's state, as a mark and a word
const WORK_ICON = { todo: "note", doing: "arrows-clockwise", done: "check-circle", open: "warning-circle", draft: "pencil-simple-line", merged: "check-circle", closed: "x" };

function workRow(r, source) {
  const li = el("li", "chat work st-" + r.state);
  li.setAttribute("role", "option");
  li.work = r;
  li.title = [r.key, r.status, r.who].filter(Boolean).join(" · ");
  const mark = el("span", "wk-mark");
  mark.appendChild(icon(r.kind === "pr" ? "code" : r.kind === "Bug" ? "bug" : WORK_ICON[r.state] || "note"));
  const name = el("span", "name");
  name.appendChild(el("span", "t", r.title || r.key));
  const status = source === "github" ? t(r.status) : r.status;
  const prev = el("span", "prev", [r.key, status, r.who].filter(Boolean).join(" · "));
  li.append(mark, name, el("span", "when", r.ms ? listTime(r.ms) : ""), prev);
  return li;
}

function openWork(r) {
  invoke("open_url", { url: r.url }).catch((e) => toast(String(e)));
}

function workSectionMenu(key, anchor) {
  const l = workLists.find((x) => "work:" + x.id === key);
  if (!l) return;
  const got = workRows.get(l.id) || {};
  showMenu([
    { icon: "arrows-clockwise", label: t("Refresh"), act: () => readWork(l.id) },
    got.page && { icon: "arrow-square-out", label: l.source === "jira" ? t("Open in Jira") : t("Open in GitHub"), act: () => invoke("open_url", { url: got.page }).catch(() => {}) },
    { icon: "pencil-simple", label: t("Edit list"), act: () => workListDialog(l.source, l) },
    { icon: "gear-six", label: t("Accounts"), act: () => openSettings("accounts") },
    "-",
    { icon: "trash", label: t("Remove list"), act: () => confirmDialog(t("Remove the list {0}?", { 0: l.name }), t("Remove"), async () => {
      try {
        await invoke("work_remove_list", { id: l.id });
      } catch (e) {
        return toast(t("Couldn't: {0}", { 0: e }));
      }
      workRows.delete(l.id);
      keepWorkRows();
      loadWork();
    }) },
  ].filter(Boolean), anchor);
}

const WORK_HINT = {
  jira: "Paste the JQL, or the address of Jira's page with the filter (its site comes with it). E.g. assignee = currentUser() AND statusCategory != Done ORDER BY updated DESC",
  github: "Paste the filter of GitHub's issues page, or its address (the repo comes with it). E.g. is:pr is:open review-requested:@me. Empty: the repository's open ones.",
};

// a new list, or `l` changed: its name and filter; the account too, if missing
async function workListDialog(source, l) {
  if (!LIVE) return toast(t("Offline: showing the cache"));
  const acc = await invoke("work_accounts").catch(() => ({ jira: [], github: [] }));
  const accounts = source === "jira" ? acc.jira.map((a) => [a.key, `${a.email} · ${a.site.replace(/^https?:\/\//, "")}`]) : acc.github.map((a) => [a.login, a.login]);
  if (!accounts.length) {
    toast(source === "jira" ? t("Add a Jira account first") : t("Add a GitHub account first"));
    return openSettings("accounts");
  }
  modal(l ? t("Edit list") : source === "jira" ? t("New Jira list") : t("New GitHub list"), (card, close) => {
    card.classList.add("work-dialog");
    const name = el("input", "field");
    name.placeholder = t("Name the list");
    name.maxLength = 60;
    name.value = l ? l.name : "";
    // whose account reads it: chosen when there is more than one
    const account = el("select", "field");
    for (const [v, label] of accounts) account.appendChild(Object.assign(el("option", null, label), { value: v }));
    if (l && l.account) account.value = l.account;
    account.hidden = accounts.length < 2;
    const filter = el("textarea", "field");
    filter.rows = 3;
    filter.placeholder = source === "jira" ? "JQL" : "is:pr is:open review-requested:@me";
    filter.value = l ? l.filter : "";
    // GitHub's: which repository (yours offered as you type), unless the filter or its address says
    let repo = null;
    if (source === "github") {
      repo = el("input", "field");
      repo.placeholder = t("Repository (owner/name)");
      repo.value = l ? l.repo || "" : "";
      repo.setAttribute("list", "wk-repos");
      const opts = el("datalist");
      opts.id = "wk-repos";
      const repos = () => invoke("work_github_repos", { account: account.value }).then((names) => opts.replaceChildren(...names.map((n) => Object.assign(el("option"), { value: n })))).catch(() => {});
      repos();
      account.addEventListener("change", repos);
      card.append(repo, opts);
    }
    const err = el("p", "hint fail");
    err.hidden = true;
    card.append(name, account, filter, el("p", "hint", t(WORK_HINT[source])), err);
    if (repo) card.insertBefore(repo, account.nextSibling);
    const row = el("div", "btns");
    const cancel = el("button", "btn", t("Cancel"));
    cancel.addEventListener("click", close);
    const ok = el("button", "btn primary", l ? t("Save") : t("Create"));
    row.append(cancel, ok);
    card.appendChild(row);
    ok.addEventListener("click", async () => {
      try {
        const id = await invoke("work_save_list", { id: l ? l.id : null, name: name.value || filter.value.slice(0, 40), source, filter: filter.value, repo: repo ? repo.value : null, account: account.value });
        close();
        workRows.delete(id);
        await loadWork();
        readWork(id);
      } catch (e) {
        err.textContent = String(e);
        err.hidden = false;
      }
    });
    setTimeout(() => (l ? filter : name).focus(), 0);
  });
}

// how to make a token: a button to its page, then each step
function tokenSteps(card, url, label, steps, note) {
  const how = el("div", "hint wk-how");
  const go = el("button", "btn small");
  go.append(icon("arrow-square-out"), el("span", null, label));
  go.addEventListener("click", () => invoke("open_url", { url }).catch(() => {}));
  const list = el("ol");
  for (const s of steps) list.appendChild(el("li", null, t(s)));
  how.append(go, list);
  if (note) how.appendChild(el("p", null, t(note)));
  card.appendChild(how);
}

function tokenField(card, ph, type = "text") {
  const i = el("input", "field");
  i.placeholder = ph;
  i.type = type;
  card.appendChild(i);
  return i;
}

// a Jira account (Settings ▸ Accounts): its site, your e-mail and an API
// token, checked with Jira; `then` once added
function addJiraAccount(then) {
  modal(t("Add a Jira account"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://id.atlassian.com/manage-profile/security/api-tokens", t("Open Atlassian's API tokens page"), [
      "Sign in with the Atlassian account you use at work, if asked.",
      "Click \"Create API token\" (not \"Create API token with scopes\": those work at another address, not here).",
      "Name: ttuyrmsh. Expires on: as far as it lets you (up to a year). Click \"Create\".",
      "Click \"Copy\": the token isn't shown again once the window closes.",
      "Below: the site is the address you open Jira at (company.atlassian.net), the e-mail is your Atlassian login's, the token is the one copied.",
    ], "If the page doesn't open: your photo at the top right of Jira → Manage account → Security → Create and manage API tokens.");
    const site = tokenField(card, t("Site (company.atlassian.net)"));
    const email = tokenField(card, t("Your Atlassian e-mail"));
    const token = tokenField(card, t("API token"), "password");
    workDialogButtons(card, close, async () => {
      await invoke("work_add_jira", { site: site.value, email: email.value, token: token.value });
      toast(t("Jira account added"));
      if (then) then();
    });
    setTimeout(() => site.focus(), 0);
  });
}

// a GitHub account by a token (Settings ▸ Accounts): a classic one, its
// page opening with the name and the boxes it needs ticked
function addGithubAccount(then) {
  modal(t("Add a GitHub account"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://github.com/settings/tokens/new?description=ttuyrmsh&scopes=repo,read:org", t("Open GitHub's new token page"), [
      "In the browser, sign in to GitHub with the account the lists are for (the company's, or yours). The page makes the token for whoever is signed in.",
      "The page \"New personal access token (classic)\" opens with the note ttuyrmsh and the boxes \"repo\" and \"read:org\" ticked: leave them so.",
      "Expiration: pick one (90 days, or longer). When it runs out, add a new one here.",
      "Click \"Generate token\" at the foot and copy it (it starts with ghp_): it is shown only once.",
      "If the company's organization uses single sign-on: on the tokens list, click \"Configure SSO\" beside this token and \"Authorize\" for the organization. Without it, its repositories don't show.",
      "Paste it below.",
    ]);
    const token = tokenField(card, t("Token (ghp_…)"), "password");
    workDialogButtons(card, close, async () => {
      const login = await invoke("work_add_github", { token: token.value });
      toast(t("GitHub account {0} added", { 0: login }));
      if (then) then();
    });
    setTimeout(() => token.focus(), 0);
  });
}

// Claude's Anthropic API key (Settings ▸ Accounts)
function addClaudeKey(then) {
  modal(t("Set an API key"), (card, close) => {
    card.classList.add("work-dialog");
    tokenSteps(card, "https://console.anthropic.com/settings/keys", t("Open Anthropic's API keys page"), [
      "Sign in to the Anthropic Console with the account that pays for the use.",
      "Click \"Create Key\", name it ttuyrmsh and click \"Add\".",
      "Copy the key (it starts with sk-ant-): it is shown only once.",
      "Paste it below. Claude's features run with it from then on.",
    ]);
    const key = tokenField(card, "sk-ant-…", "password");
    workDialogButtons(card, close, async () => {
      await invoke("work_set_claude", { key: key.value });
      toast(t("API key set"));
      if (then) then();
    });
    setTimeout(() => key.focus(), 0);
  });
}

// Cancel and Save; what Save does fails in the card, not closing it
function workDialogButtons(card, close, save) {
  const err = el("p", "hint fail");
  err.hidden = true;
  card.appendChild(err);
  const row = el("div", "btns");
  const cancel = el("button", "btn", t("Cancel"));
  cancel.addEventListener("click", close);
  const ok = el("button", "btn primary", t("Save"));
  row.append(cancel, ok);
  card.appendChild(row);
  ok.addEventListener("click", async () => {
    ok.disabled = true;
    try {
      await save();
      close();
    } catch (e) {
      err.textContent = String(e);
      err.hidden = false;
    }
    ok.disabled = false;
  });
}

// what is on screen, read again now and then
setInterval(() => {
  if (!LIVE || document.hidden) return;
  for (const l of workLists) if (isOpenSec("work:" + l.id, true) && Date.now() - ((workRows.get(l.id) || {}).at || 0) > WORK_STALE) readWork(l.id);
}, 60e3);

loadWork();
