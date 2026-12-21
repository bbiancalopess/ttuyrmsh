# E-mail: Graph for the data, Outlook web's channel for the push

Mapped 2026-12-21 from a headless Outlook web on the user's account and
tried with ttuyrmsh's own token (no browser). Two test e-mails, sent
between the user's own addresses, are the only writes. Ids and addresses
below are placeholders.

## The token we already have

The refresh token of the Teams client id (`1fec8e78-…`) mints, with no
new consent:

| Resource | Mail scopes in `scp` |
|---|---|
| `https://graph.microsoft.com` | `Mail.ReadWrite Mail.Send MailboxSettings.ReadWrite` (and `Calendars.*`) |
| `https://outlook.office.com` | `Mail.ReadWrite Mail.Send EWS.AccessAsUser.All` |

Outlook web uses its own client id (`9199bf20-…`) against
`outlook.office.com`, but the notification channel takes our token too.

## Data: Microsoft Graph

`/me/mailFolders`, `/me/messages`, `/me/mailFolders/{id}/messages/delta`,
`/me/sendMail`, drafts, attachments, `inferenceClassification` (Focused /
Other). Tried: `$search` finds a message seconds after it arrives.

Not used: EWS (Exchange Online blocks it tenant by tenant from
2026-10-01 and retires it on 2027-04-01) and Outlook REST v2 (gone).
Outlook web's own `owa/service.svc?action=…` (FindItem, FindFolder,
GetItem…) works too but is its private, changing shape; keep it for what
Graph lacks.

## Push: `owa/notificationchannel` (SignalR over Server-Sent Events)

Graph's push is webhooks, which need a public URL. Outlook web gets new
mail from a SignalR hub instead. Headers on every call:
`Authorization: Bearer <outlook.office.com token>` and
`X-AnchorMailbox: PUID:<puid>@<tid>` (both claims of the token). Two
things are not optional, though nothing fails without them (the channel
comes up, the subscriptions say `SuccessfullyCreated`, and no message
ever arrives):

- **The cookies** each answer sets, sent back on every later request of
  the channel: they keep it on the server that holds it. Without them not
  even the folder counts come.
- **A `TimeZoneContext`** in the subscription's header: without it the
  folder counts come and the rows of the inbox do not.

An empty POST (the negotiate) needs `Content-Length: 0`, or it is a 411.

1. `POST https://outlook.office.com/owa/notificationchannel/negotiate?cid=<uuid>&UA=0&negotiateVersion=1`
   (empty body) → `{connectionId, connectionToken, availableTransports:
   [ServerSentEvents]}`. `cid` is a uuid we make; it is also the
   `ChannelId` of every subscription.
2. `GET …/owa/notificationchannel?cid=<uuid>&UA=0&id=<connectionToken>`
   with `Accept: text/event-stream`: the stream. Each `data:` line holds
   one or more JSON records, each ending in `\x1e`.
3. `POST` the same URL, `text/plain`: `{"protocol":"json","version":1}\x1e`
   (handshake), then `{"type":6}\x1e` every 15 s (ping; Outlook web does
   the same).
4. Subscribe: `POST …/owa/service.svc?action=SubscribeToNotification&app=Mail&n=1`,
   headers `Action: SubscribeToNotification`, `x-req-source: Mail`,
   `Prefer: IdType="ImmutableId"`, JSON body:

```json
{"request": {"__type": "NotificationSubscribeJsonRequest:#Exchange",
  "Header": {"__type": "JsonRequestHeaders:#Exchange", "RequestServerVersion": "V2018_01_08",
    "TimeZoneContext": {"__type": "TimeZoneContext:#Exchange",
      "TimeZoneDefinition": {"__type": "TimeZoneDefinitionType:#Exchange", "Id": "E. South America Standard Time"}}}},
 "subscriptionData": [
  {"__type": "SubscriptionData:#Exchange", "SubscriptionId": "HierarchyNotification",
   "Parameters": {"__type": "SubscriptionParameters:#Exchange", "NotificationType": "HierarchyNotification", "ChannelId": "<uuid>"}},
  {"__type": "SubscriptionData:#Exchange", "SubscriptionId": "row-inbox",
   "Parameters": {"__type": "SubscriptionParameters:#Exchange", "NotificationType": "RowNotification",
     "FolderId": "<inbox id: Graph's ImmutableId with - → + and _ → />", "FocusedViewFilter": -1,
     "IsConversation": false, "Filter": "All", "ChannelId": "<uuid>", "ShapeName": "MailListItem",
     "SortBy": [{"__type": "SortResults:#Exchange", "Order": "Descending",
       "Path": {"__type": "PropertyUri:#Exchange", "FieldURI": "ReceivedOrRenewTime"}}]}}]}
```

   The answer lists each subscription with `SuccessfullyCreated`.
   `UnreadCountNotification` with our own `MailboxId` answered "not
   supported" (Outlook web uses it for other mailboxes it shows); a made-up
   `NewMailNotification` is accepted but never fires.

What arrives (`{"type":1,"target":"syncMessage","arguments":[[ … ]]}`):

- `{"id":"pg","data":"alive1"|"update","mark":n}`: keep-alive and
  sequence marks; `{"id":"ChannelReady"}` once at the start.
- `HierarchyNotification`: `{folderId, displayName, parentFolderId,
  itemCount, unreadCount, EventType: "RowModified"}`: unread counts.
- `row-inbox` (our id): `{Item: {ItemId, ParentFolderId, ConversationId,
  Subject, From, Sender, DateTimeReceived, IsRead, HasAttachments,
  Importance, Flag, Preview, …}}`, the same message several times as the
  server adds to it (size grows, `LastModifiedTime` changes).

Tried: a message sent from outside arrived on the stream about 7 s after
it was sent, within a second of the server receiving it. The row has
enough (sender, subject, preview) for a desktop notification without
asking Graph.

## Outlook's first-contact tip

A message from someone you rarely hear from starts with Outlook's own tip
("You don't often get email from … Learn why this is important"): a table
with a link to `aka.ms/LearnAboutSenderIdentification`, in `body`,
`uniqueBody` and the first line of the preview. It is not what the sender
wrote: the innermost table holding that link is cut, and the preview's
first line.

## Plan

- Graph for everything that reads or writes; the channel is only the
  doorbell: on a row event, read the inbox again (and the open thread).
  Built (2026-12-21): `ttuyrmsh mail [--watch] [--open N]` and the GUI's
  E-mail tab.
- No channel (token refused, network): delta every 30–60 s.
- Ids: Graph with `Prefer: IdType="ImmutableId"`; the channel's are the
  same bytes in standard base64.

## Changing mail

Graph's `$batch` (POST `/v1.0/$batch`, up to 20 requests) with, per message:
`PATCH /me/messages/{id}` `{"isRead": bool}` or `{"flag": {"flagStatus":
"flagged" | "notFlagged"}}`; `POST /me/messages/{id}/move`
`{"destinationId": "<folder id or archive / deleteditems>"}` (Outlook's
delete is a move to Deleted Items). With `Prefer: IdType="ImmutableId"` a
message keeps its id when it moves. A thread in a folder is the folder's
messages with its `conversationId`; "unread" marks only the newest, as
Outlook. Checked live on a test mail: read, unread, flag, unflag, archive,
back to the inbox, delete.

## Pictures

Always shown (the user does not mind senders seeing it was opened). A
picture from the web goes through the app's own `media://` scheme, fetched
by us without any token, as chats' link previews. One sent with the
message (`<img src="cid:…">`) is among its attachments:
`GET /me/messages/{id}/attachments` gives each `contentId` (between <>) and
`contentBytes` (base64); kept in the private image folder under
`mailcid:<message id>:<content id>`.

## The quoted history

Each message's full `body` is read with its `uniqueBody`.
`mail::history::split` finds the quoted headers in its text (Outlook's
"De: / Enviado: / Para: / Cc: / Assunto:" or From, Sent, To, Subject, in
web and desktop shapes; Gmail's "Em <date>, <name> <address> escreveu:" or
"On … wrote:") and cuts the HTML there; the sanitizer mends the cut tags.
`mail::with_history` adds each quoted message not already held (same
person and within 3 minutes, or the same first words: headers are written
in the sender's time zone) once, in time order. Checked on the real
mailbox (sent threads: every quoted message matched one held, none missed)
and on a test mail with two Gmail quotes. Answers to invitations
("Aceito: …") have no body: a line in the thread, not a bubble.

## Answering and forwarding

`POST /me/messages/{id}/createReplyAll` (or `createReply`,
`createForward`) gives Outlook's own draft, its body already holding the
history as Outlook writes it; our HTML goes right after its `<body>`, the
people and body with one `PATCH`, files with `POST …/attachments` (base64,
under 3 MB each; a pasted picture inline, `isInline` and a `contentId` the
text names as `cid:`), then `POST …/send`. A draft that fails on the way
is deleted. Reply all, as Outlook: the sender and everyone it went to, you
left out; for your own message, those you wrote to. People to write to
come from `GET /me/people?$search="…"` (those you write to most first,
outside the company too). Checked live between the user's own two
addresses: reply all and forward arrived with the history below.

## Your signature

Outlook keeps your signatures in the cloud ("roaming" signatures), and
Graph has no API for them. Outlook web reads them from its own settings
service, with Outlook's token and `X-AnchorMailbox`:

1. `GET https://outlook.cloud.microsoft/ows/v1/OutlookCloudSettings/settings/?settingname=signaturehtml,roaming_new_signature,roaming_reply_signature`
   gives which signature is the default for new mail and for answers (by
   name; the names' case varies, so compare them ignoring it), and the old
   single OWA one (`signaturehtml`).
2. `GET …/settings/account?settingname=<that name>` with `x-islargesetting: true`
   gives that signature: the item with `secondaryKey` `htm` is its HTML
   (`txt`, its text).

Its pictures come written into it (`data:` URIs). Outlook sends them as the
message's inline attachments (`cid:`), and so do we (`mail::signed`): Gmail
shows no `data:` pictures. The signature goes under our words, in
Outlook's `<div id="Signature" data-signature-name="…">` block; answers and
forwards take the one for answers. It is read at most every ten minutes;
when it can't be read, the mail goes without it. `ttuyrmsh mail
--signature` prints both.
