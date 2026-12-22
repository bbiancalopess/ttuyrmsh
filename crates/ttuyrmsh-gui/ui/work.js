"use strict";
// Lists of your own of Jira issues and GitHub issues and pull requests:
// each a section of the chat list, after e-mail's, from a filter you paste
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
  drawChats();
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
  drawChats();
}

function workSections() {
  if (!LIVE) return [];
  return workLists.map((l) => {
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
        if (icons[key]) head.appendChild(Object.assign(icon(icons[key]), { classList: "ico own" }));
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
        if (!got.rows.length) ul.appendChild(el("li", "nothing", t("Nothing here")));
        for (const r of got.rows) ul.appendChild(workRow(r, l.source));
      },
    };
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
    { icon: "gear-six", label: l.source === "jira" ? t("Jira account") : t("GitHub account"), act: () => workAccountDialog(l.source) },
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
  const acc = await invoke("work_accounts").catch(() => ({}));
  const needs = source === "jira" ? !acc.jira_token : !acc.github_token && !acc.github_gh;
  if (needs) return workAccountDialog(source, () => workListDialog(source, l));
  modal(l ? t("Edit list") : source === "jira" ? t("New Jira list") : t("New GitHub list"), (card, close) => {
    card.classList.add("work-dialog");
    const name = el("input", "field");
    name.placeholder = t("Name the list");
    name.maxLength = 60;
    name.value = l ? l.name : "";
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
      invoke("work_github_repos").then((names) => opts.replaceChildren(...names.map((n) => Object.assign(el("option"), { value: n })))).catch(() => {});
      card.append(repo, opts);
    }
    const err = el("p", "hint fail");
    err.hidden = true;
    card.append(name, filter, el("p", "hint", t(WORK_HINT[source])), err);
    if (repo) card.insertBefore(repo, name.nextSibling);
    const row = el("div", "btns");
    const cancel = el("button", "btn", t("Cancel"));
    cancel.addEventListener("click", close);
    const ok = el("button", "btn primary", l ? t("Save") : t("Create"));
    row.append(cancel, ok);
    card.appendChild(row);
    ok.addEventListener("click", async () => {
      try {
        const id = await invoke("work_save_list", { id: l ? l.id : null, name: name.value || filter.value.slice(0, 40), source, filter: filter.value, repo: repo ? repo.value : null });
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

// Jira: its site, your e-mail and an API token; GitHub: a token, or gh's
async function workAccountDialog(source, then) {
  const acc = await invoke("work_accounts").catch(() => ({}));
  modal(source === "jira" ? t("Jira account") : t("GitHub account"), (card, close) => {
    card.classList.add("work-dialog");
    const fields = [];
    const field = (ph, value, type = "text") => {
      const i = el("input", "field");
      i.placeholder = ph;
      i.value = value || "";
      i.type = type;
      card.appendChild(i);
      fields.push(i);
      return i;
    };
    let site, email, token;
    if (source === "jira") {
      site = field("acme.atlassian.net", acc.jira_site);
      email = field(t("Your e-mail in Jira"), acc.jira_email);
      token = field(acc.jira_token ? t("API token (set; blank keeps it)") : t("API token"), "", "password");
      // how to make one, as Atlassian says: the page, then the steps
      const how = el("div", "hint wk-how");
      const page = el("a", "link", "id.atlassian.com/manage-profile/security/api-tokens");
      page.href = "#";
      page.addEventListener("click", (e) => {
        e.preventDefault();
        invoke("open_url", { url: "https://id.atlassian.com/manage-profile/security/api-tokens" }).catch(() => {});
      });
      const p1 = el("p");
      p1.append(t("1. Open the tokens page: "), page);
      const steps = el("ol");
      for (const s of [
        "Or: your photo at the top right of any Atlassian product → Manage account → Security → Create and manage API tokens.",
        "Click Create API token, name it (e.g. ttuyrmsh) and pick when it expires (1 to 365 days).",
        "Click Create and copy the token at once: it isn't shown again.",
        "Paste it here with the e-mail of your Atlassian account. It stays on this computer.",
      ]) steps.appendChild(el("li", null, t(s)));
      how.append(p1, steps);
      card.appendChild(how);
    } else {
      token = field(acc.github_token ? t("Token (set; blank uses gh's)") : t("Token"), "", "password");
      card.appendChild(el("p", "hint", acc.github_gh ? t("Without a token of its own, the app uses the gh program's login, as now.") : t("A token from github.com → Settings → Developer settings, with read access to issues and pull requests; or log in with the gh program.")));
    }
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
      try {
        if (source === "jira") await invoke("work_set_jira", { site: site.value, email: email.value, token: token.value });
        else await invoke("work_set_github", { token: token.value });
        close();
        for (const l of workLists) if (l.source === source) workRows.delete(l.id);
        drawChats();
        if (then) then();
      } catch (e) {
        err.textContent = String(e);
        err.hidden = false;
      }
    });
    setTimeout(() => fields[0].focus(), 0);
  });
}

// what is on screen, read again now and then
setInterval(() => {
  if (!LIVE || document.hidden) return;
  for (const l of workLists) if (isOpenSec("work:" + l.id, true) && Date.now() - ((workRows.get(l.id) || {}).at || 0) > WORK_STALE) readWork(l.id);
}, 60e3);

loadWork();
