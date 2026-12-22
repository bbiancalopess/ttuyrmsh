# Jira and GitHub lists

Lists of your own, each a section of the chat list after e-mail's
(`crates/ttuyrmsh-gui/ui/work.js`), from a filter you paste
(`crates/ttuyrmsh-teams/src/work.rs`). A row opens on the web.

| | Jira Cloud | GitHub |
|---|---|---|
| Filter | JQL, or the address of a page with `?jql=` or `?filter=N` (its site comes with it) | The issues page's filter, or its address (`/owner/repo/issues?q=`, `/pulls`, `github.com/issues?q=`): the repo comes with it as `repo:`; `sort:` becomes the search's order |
| Call | `GET {site}/rest/api/3/search/jql?jql=&maxResults=50&fields=summary,status,assignee,updated,issuetype` | `GET https://api.github.com/search/issues?q=&per_page=50` |
| Account | Basic: your e-mail and an API token (id.atlassian.com), checked with `/rest/api/3/myself`; as many as you have, one per site and e-mail | Bearer: tokens pasted in Settings (a classic token with `repo` and `read:org`, checked with `/user`), as many accounts as you have; without one, the gh program's logins (`gh auth status --json hosts`, `gh auth token --user`) |
| State | the status's category: new → todo, indeterminate → doing, done | open, draft, merged, closed |

Accounts are set in Settings ▸ Accounts; each list names its own (Jira's: else the one for its site). The lists and the accounts are kept in the cache's own values (`worklist`,
`workaccount`); the last rows of each list in the page's localStorage,
read again after five minutes while the section is open.

Settings ▸ Accounts also holds Microsoft's account (Teams, Outlook), a
switch for each of e-mail, Jira, GitHub and Claude (`feature:<name>` in
localStorage), and Claude's Anthropic API key (it runs `claude` with
`ANTHROPIC_API_KEY`; without one, the claude program's own login).
