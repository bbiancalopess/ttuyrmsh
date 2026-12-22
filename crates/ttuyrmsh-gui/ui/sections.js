"use strict";
// One dialog for a section of any block: a Teams section (app.js), an
// Outlook folder (mail.js) or a Jira or GitHub list (work.js). Each field
// shows where it means something:
//
//              name   icon  color  show            order   query
//   Teams      yours  ✓     ✓      all/unread      yours   -
//   Outlook    -      ✓     ✓      all/unread      -       -
//   lists      ✓      ✓     ✓      all/only open   -       filter, repo, account
//
// Icon, color and the e-mail's and lists' "show" are kept only here (the
// own table); a Teams section's name, show and order go to Teams.

// a section's color, as its icon: key → "#rrggbb" (stored as "color:<key>")
const SEC_COLORS = ["", "#c4314b", "#e97548", "#c19c00", "#13a10e", "#038387", "#0f6cbd", "#7f85f5", "#b146c2", "#8a8886"];
const secColor = (key) => icons["color:" + key] || "";
// e-mail's and lists' "show": key → "unread" | "open" (localStorage, as their open state)
const secView = JSON.parse(localStorage.getItem("sectionView") || "{}");
function setSecView(key, v) {
  if (v) secView[key] = v;
  else delete secView[key];
  localStorage.setItem("sectionView", JSON.stringify(secView));
}

// a section head's color: its icon and name take it
function tintHead(head, key) {
  const c = secColor(key);
  if (c) {
    head.style.setProperty("--sec-color", c);
    head.classList.add("tinted");
  }
}

// what: {kind: "chat", sec} | {kind: "mail", folder, name} | {kind: "work", source, list?}
async function sectionDialog(what) {
  if (!LIVE) return toast(t("Offline: showing the cache"));
  const key = what.kind === "chat" ? what.sec.id : what.kind === "mail" ? "mail:" + what.folder.id : what.list ? "work:" + what.list.id : null;
  // a list's accounts: read first, to say so when there is none
  let accounts = [];
  if (what.kind === "work") {
    const acc = await invoke("work_accounts").catch(() => ({ jira: [], github: [] }));
    accounts = what.source === "jira" ? acc.jira.map((a) => [a.key, `${a.email} · ${a.site.replace(/^https?:\/\//, "")}`]) : acc.github.map((a) => [a.login, a.login]);
    if (!accounts.length) {
      toast(what.source === "jira" ? t("Add a Jira account first") : t("Add a GitHub account first"));
      return openSettings("accounts");
    }
  }
  const yours = what.kind === "chat" && what.sec.kind !== "recent";
  const l = what.list;
  const title = what.kind === "work" && !l ? (what.source === "jira" ? t("New Jira list") : t("New GitHub list")) : t("Edit section");
  modal(title, (card, close) => {
    card.classList.add("work-dialog", "sec-dialog");
    const field = (label, ...nodes) => {
      const box = el("div", "sec-field");
      box.append(el("label", null, label), ...nodes);
      card.appendChild(box);
      return box;
    };
    // name: Teams' (yours), a list's; a folder's is Outlook's
    let name = null;
    if (yours || what.kind === "work") {
      name = el("input", "field");
      name.maxLength = what.kind === "work" ? 60 : 50;
      name.placeholder = what.kind === "work" ? t("Name the list") : t("Name the section");
      name.value = what.kind === "chat" ? secName(what.sec) : l ? l.name : "";
      field(t("Name"), name);
    } else card.appendChild(el("p", "hint", what.kind === "mail" ? t("Outlook's folder {0}", { 0: what.name }) : secName(what.sec)));
    // icon and color: only here
    let pickedIcon = key ? icons[key] || "" : "";
    const grid = el("div", "icon-grid");
    for (const n of ["", ...ICONS]) {
      const b = el("button", pickedIcon === n ? "on" : "");
      b.type = "button";
      b.title = n ? "" : t("No icon of its own");
      b.appendChild(icon(n || "x"));
      b.addEventListener("click", () => {
        pickedIcon = n;
        for (const o of grid.children) o.classList.toggle("on", o === b);
      });
      grid.appendChild(b);
    }
    field(t("Icon"), grid);
    let pickedColor = key ? secColor(key) : "";
    const swatches = el("div", "swatches");
    for (const c of SEC_COLORS) {
      const b = el("button", "swatch" + (pickedColor === c ? " on" : ""));
      b.type = "button";
      b.title = c ? c : t("No color");
      if (c) b.style.background = c;
      else b.appendChild(icon("x"));
      b.addEventListener("click", () => {
        pickedColor = c;
        for (const o of swatches.children) o.classList.toggle("on", o === b);
      });
      swatches.appendChild(b);
    }
    field(t("Color"), swatches, el("p", "hint", t("Only you see the icon and the color, only here.")));
    // show: all, or the unread (Teams', Outlook's) or the open (a list's)
    const narrow = what.kind === "work" ? "open" : "unread";
    let show = what.kind === "chat" ? (what.sec.unread ? "unread" : "") : key ? secView[key] || "" : "";
    const choice = (options, now, set) => {
      const box = el("div", "chips seg");
      for (const [v, label] of options) {
        const b = el("button", now === v ? "on" : "", label);
        b.type = "button";
        b.addEventListener("click", () => {
          set(v);
          for (const o of box.children) o.classList.toggle("on", o === b);
        });
        box.appendChild(b);
      }
      return box;
    };
    field(t("Show"), choice([["", t("All")], [narrow, narrow === "open" ? t("Only open") : t("Unread only")]], show, (v) => (show = v)));
    // order: a section of yours
    let sort = yours ? what.sec.sort : null;
    if (yours) field(t("Sort"), choice([["custom", t("Custom")], ["recent", t("Most recent")]], sort, (v) => (sort = v)));
    // a list's query: whose account, which repository, the filter
    let account = null, repo = null, filter = null;
    if (what.kind === "work") {
      account = el("select", "field");
      for (const [v, label] of accounts) account.appendChild(Object.assign(el("option", null, label), { value: v }));
      if (l && l.account) account.value = l.account;
      if (accounts.length > 1) field(t("Account"), account);
      if (what.source === "github") {
        repo = el("input", "field");
        repo.placeholder = t("Repository (owner/name)");
        repo.value = l ? l.repo || "" : "";
        repo.setAttribute("list", "wk-repos");
        const opts = el("datalist");
        opts.id = "wk-repos";
        const repos = () => invoke("work_github_repos", { account: account.value }).then((names) => opts.replaceChildren(...names.map((n) => Object.assign(el("option"), { value: n })))).catch(() => {});
        repos();
        account.addEventListener("change", repos);
        field(t("Repository"), repo, opts);
      }
      filter = el("textarea", "field");
      filter.rows = 3;
      filter.placeholder = what.source === "jira" ? "JQL" : "is:pr is:open review-requested:@me";
      filter.value = l ? l.filter : "";
      field(t("Query"), filter, el("p", "hint", t(WORK_HINT[what.source])));
    }
    const err = el("p", "hint fail");
    err.hidden = true;
    card.appendChild(err);
    // buttons: remove (what can go), cancel, save
    const row = el("div", "btns");
    if (yours || l) {
      const rm = el("button", "btn danger sec-remove", what.kind === "work" ? t("Remove list") : t("Remove section"));
      rm.addEventListener("click", () => {
        close();
        if (what.kind === "chat") removeSection(what.sec);
        else removeWorkList(l);
      });
      row.appendChild(rm);
    }
    const cancel = el("button", "btn", t("Cancel"));
    cancel.addEventListener("click", close);
    const ok = el("button", "btn primary", what.kind === "work" && !l ? t("Create") : t("Save"));
    row.append(cancel, ok);
    card.appendChild(row);
    ok.addEventListener("click", async () => {
      let k = key;
      try {
        if (what.kind === "work") {
          const id = await invoke("work_save_list", { id: l ? l.id : null, name: name.value || filter.value.slice(0, 40), source: what.source, filter: filter.value, repo: repo ? repo.value : null, account: account.value });
          k = "work:" + id;
          if (!l || l.filter !== filter.value || (l.repo || "") !== (repo ? repo.value : "") || l.account !== account.value) workRows.delete(id);
        } else if (what.kind === "chat" && yours) {
          const change = {};
          const n = name.value.trim();
          if (n && n !== secName(what.sec)) change.name = n;
          if ((show === "unread") !== !!what.sec.unread) change.unread = show === "unread";
          if (sort !== what.sec.sort) change.sort = sort;
          if (Object.keys(change).length) changeSection(what.sec, change);
        } else if (what.kind === "chat" && (show === "unread") !== !!what.sec.unread) changeSection(what.sec, { unread: show === "unread" });
      } catch (e) {
        err.textContent = String(e);
        err.hidden = false;
        return;
      }
      close();
      if (what.kind !== "chat") setSecView(k, show);
      // only here: the icon and the color
      const saves = [];
      if ((icons[k] || "") !== pickedIcon) saves.push(setIcon(k, pickedIcon));
      if (secColor(k) !== pickedColor) saves.push(setIcon("color:" + k, pickedColor));
      await Promise.all(saves);
      if (what.kind === "work") {
        await loadWork();
        const got = workRows.get(k.slice(5));
        if (!got || !got.rows) readWork(k.slice(5));
      }
      drawChats();
      if (typeof drawTasks === "function") drawTasks();
    });
    setTimeout(() => (filter && l ? filter : name || ok).focus(), 0);
  });
}
