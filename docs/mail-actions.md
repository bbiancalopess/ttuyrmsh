# A message's actions: Outlook against Teams

What you can do with one message in Outlook web (its bar and its ⋯ menu)
and in Teams, side by side, and what ttuyrmsh offers on an e-mail. The
rule (the user, 2026-12-22): cover as much of Outlook as we can, but an
e-mail's message works like a chat's. Same bar on hover, same ⋯ menu in
the same order, same words, same keys. Where both have a thing, it looks
the same. What only Outlook has sits where Teams keeps the extras.

APIs: Outlook web's own (`owa/service.svc`) first, Graph only where
nothing else does it ([`api/mail.md`](api/mail.md)). "To probe" means not
tried yet.

## Today

- **A chat's message**: a reaction bar and ⋯ on hover. The ⋯ menu has
  reply with quote (Q), forward (F), copy link, save (S), remind me, ask
  Claude, delete (Del), pin (P), read by, and mark as unread (U). Under
  "More actions": reply, edit, copy text, and edit history.
- **An e-mail's message**: no actions of its own. The thread row's menu
  has read/unread, flag, move to, archive and delete, all for the whole
  thread. The composer under the thread answers the newest message (reply
  all, reply or forward) with its people.

## The bar on hover

| Outlook | Teams | ttuyrmsh on an e-mail | API |
|---|---|---|---|
| Reactions (☺) | Reactions (👍 ❤️ 😂 😮 😢 😡) | The chat's bar: Outlook's six (👍 ❤️ 😆 😮 😢 🎉), one each, as Outlook has them | done: `ReactToItem` (ItemIds, ReactionType; "" takes yours off); `Reactions`, `OwnerReactionType` on GetItem |
| Reply | Reply (a quote of it in the box) | ↩ Reply: the box answers **this** message ("Replying to …", as chats) | `ReplyToItem` (done) |
| Reply all | (none: a chat is everyone) | ↩↩ Reply all: the default, as Outlook | `ReplyAllToItem` (done) |
| Forward | Forward (F) | → Forward: the box, with this message below | `ForwardItem` (done) |
| ⋯ | ⋯ | ⋯ | |

## The ⋯ menu

Each row gives Outlook's item, what Teams has for it, and the proposal.

| Outlook | Teams | Proposal on an e-mail | API |
|---|---|---|---|
| Share to Teams | (the reverse: Share to Outlook) | **Share in a chat**: the chats' forward dialog. The e-mail goes as a card (subject, sender, the start of its words, a link to open it) | chat send (done) and Outlook's deep link |
| Other reply actions ▸ Reply all with meeting | (none) | **Meeting with everyone**: the agenda's new meeting with the thread's people | Graph `events` (done, the only way to get a Teams link) |
| Other reply actions ▸ Reply by chat | (none) | **Chat with them**: opens your 1:1 with the sender, or a group with everyone in the e-mail | chat (done) |
| Other reply actions ▸ Forward as attachment | (none) | **Forward as attachment** | `CreateItem` with an `ItemAttachment`: to probe |
| Other reply actions ▸ Resend | (none) | **Send again** (your own messages only) | to probe |
| Delete | Delete (Del, yours only) | **Delete** (Del): this message only, to Deleted Items | `MoveItem` (done, per thread) |
| Mark as unread | Mark as unread (U) | **Mark as unread** (U): from this message on | `UpdateItem` IsRead (done) |
| Flag ▸ (today, tomorrow, this week, next week, a date) | Save (S) and Remind me ▸ (in 20 min, 1 h, 3 h, tomorrow at 9:00) | **Save** (S) flags it, and saved e-mails show in "Saved" with the chats. **Remind me** ▸ the chats' same times: a flag with a reminder | `UpdateItem` Flag with StartDate, DueDate and ReminderDueBy: to probe |
| Customize actions | (none) | Left out | |
| Report junk | (Report a concern) | **Report junk**: under "Outlook ▸" | `MarkAsJunk`: to probe |
| Report phishing | (Report a concern) | **Report phishing**: under "Outlook ▸" | Microsoft's report service: to probe |
| Block ▸ the sender | Block (a 1:1's menu) | **Block the sender**: under "Outlook ▸" | `MarkAsJunk` (adds the sender to blocked): to probe |
| Print | (none) | **Print**: the thread, laid out for paper (the webview's print) | none |
| Translate | Translate (left out in chats) | Left out for now, in both | to probe (OWA's and Teams' translation) |
| Immersive reader | Immersive reader | Left out, in both | |
| View ▸ message details, source | (none) | **Message details**: headers, the route it took (`Outlook ▸`) | `GetItem` InternetMessageHeaders: to probe |
| Download ▸ as .eml | (none) | **Save as file** (.eml) | `GetItem` MimeContent: to probe (would open attached e-mails too) |
| Advanced actions ▸ Ignore conversation | Mute (a chat's menu) | **Mute**, on the thread's row as on a chat's: what comes later goes straight to Deleted Items | done: `ApplyConversationAction` AlwaysDelete, in the message's menu (Ignore conversation) |
| Advanced actions ▸ Create rule | (none) | Later | `UpdateInboxRules`: to probe |
| (none) | Copy link | **Copy link**: Outlook web's link to this message | done: `owa/?ItemID=…&viewmodel=ReadMessageItem` (not yet opened in a browser) |
| (none) | Ask Claude about this | **Ask Claude about this**: the same | done: a dialog on the thread up to that message, with follow-ups (no frame: frames live on a chat's messages) |
| (none) | Copy text | **Copy text** (under "More actions") | none |
| (none) | Pin for everyone (P) | **Pin** the thread to the top of its section, as a chat's pin. Yours only: e-mail has no "everyone" | Outlook's pin (`RenewTime`): to probe |
| (none) | Edit, edit history, read by | None: a sent e-mail can't be changed. Read receipts are left out | |

## Decided (the user, 2026-12-22)

- **Each its own menu**, no "Outlook ▸" submenu: an e-mail's ⋯ has what
  e-mail does, a chat's what a chat does. Where they share a thing, it is
  the same item (words, icon, place), so neither feels strange.
- **Saved together**: saved (flagged) e-mails under the chats' saved
  messages, a line between.
- **Remind me** as the chats' (the same times), done with Outlook's own
  flag and reminder, so it rings in Outlook too.
- **Share in a chat is Forward**: the chats' forward dialog. A chat picked
  gets the e-mail as your message (subject, sender, its text); a person
  picked (any address) gets it by e-mail.

## Done (2026-12-22)

On hover: Reply, Reply all, Forward, ⋯ (each answers **this** message,
"Replying to …" over the box). The ⋯: Reply, Reply all, Forward, Save /
Remove from saved, Remind me ▸, Delete, "-", Mark as unread, "-", Chat
with the sender, Chat with everyone, Meeting with everyone, "-", More
actions ▸ Copy text. Checked live on a test mail: remind (flag, reminder
at the time asked), unflag (reminder gone), unread; delete as a thread's.

Then reactions (the bar's first four and ☺ for all six; a chip toggles
yours), Copy link, Ask Claude (the bar's ✦ and the menu) and Ignore
conversation. Checked live on a test mail: each reaction (Outlook
refuses "angry"), changing and removing yours, ignore on and off.

Then (2026-12-23), after "Ignore conversation": Message details (the
headers, read from the top of the message's MIME: `GetItem` with
`InternetMessageHeaders` came back empty), Save as file (.eml, `GetItem`
`IncludeMimeContent`, to the downloads folder) and Print (a plain copy of
the thread, the webview's print). Details and .eml read live on a real
message; print not tried in the app (it opens the system's print dialog).

Still to do: stop ignoring (from Deleted Items), forward as attachment,
send again, junk, phishing, block.

## The order, as Teams'

On an e-mail's ⋯: Reply / Reply all / Forward first (the bar's again, for
the keyboard), then Copy link, Save (S), Remind me ▸, Ask Claude, Delete
(Del), "-", Mark as unread (U), "-", Chat with them, Meeting with
everyone, "-", what only e-mail has (forward as attachment, send again,
report junk, report phishing, block the sender, message details, save as
file, print), More actions ▸ (copy text).

Keys, as the chats': F forward, S save, U unread, Del delete. R reply and
A reply all, as Outlook's.
