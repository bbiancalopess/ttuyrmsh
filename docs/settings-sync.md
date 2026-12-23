# Settings worth syncing

What Teams' and Outlook's own Settings offer (seen on 2026-12-22), filtered
for us. The rule: a setting that exists on the platform is **the
platform's**: we read it from there and write it back there, so a change
in Teams or Outlook shows here and one made here shows there. Only what
the platforms don't have (our density, our storage, our Claude) is kept
locally.

Columns: **Keep?** yes / later / no. **Where** is our section. **API** is
what we know of the call; "probe" means it still has to be found in the
web app's own traffic (as the mail calls were), never guessed.

## Teams

| Setting | Keep? | Where | API |
|---|---|---|---|
| Show message previews in the list | yes, synced | Chats | chat service `/v1/users/ME/properties`: `simpleCollabUserSettings` (a JSON text) `.hasUserEnabledMessagePreviews`; written whole with PUT `?name=simpleCollabUserSettings` |
| Message density (comfy / compact) | yes, synced | Chats | same properties: `messageDensity` COMFY / COMPACT; PUT `?name=messageDensity` |
| Open a chat at the last read / newest message | yes | Chats | read and write: userPersonalSettings.messagingSettings.navigateToLastReadMessage (Teams web reads it through GraphQL userPreferences; default on unless the organization lands chats on the newest). GUI only for now: the TUI still opens at the line |
| Enter sends / Enter is a new line | yes, ours | Chats | Teams offers it only on the desktop app (`enableConfigureEnterToSend` is on for desktop platforms only), no account setting to follow |
| Read receipts | yes, synced | Chats | same properties: `readReceiptsEnabled` "true" / "false" (missing: on); PUT `?name=readReceiptsEnabled` |
| Suggested replies | no | | |
| Chats and channels combined / separate | later (we have sections) | | |
| Mute all notifications except calls and meetings | yes, synced | Chats | same properties: `userPersonalSettings` (a JSON text, written whole with PUT `?name=userPersonalSettings`, as Teams web's settings page does) `.toastSettings.muteGenericNotifications` On / Off |
| Always allow urgent and priority contacts | yes, synced (urgent messages) | Chats | `.toastSettings.allowUrgentNotifications` On / Off |
| Play sounds with notifications | yes, synced | Chats | `.soundsSettings.alertSound` All / Off; we ask the desktop for silence (`suppress-sound`) |
| Message preview in notifications | yes, synced | Chats | `.toastSettings.ShowPreviewInToasts` On / Off |
| Show notifications during calls and meetings | yes, synced (by your status: in a call, meeting, presenting) | Chats | `.toastSettings.MuteNotificationsDuringMeetings` On (hidden) / Off |
| Chat message notifications (banner / off) | yes, synced | Chats | `userPersonalSettings`: banner is `toastSettings.Chat` and `activityGenerationSettings.Chat` true, off all three (toast, email, activity) false, as Teams web's code writes them |
| @mentions of you, likes and reactions (banner and Activity / Activity / off) | yes, synced | Chats | each kind under two names, both written: `MentionInChat_Person_v2` + `Mention_Person`, `LikeInChat_v2` + `Like`. Teams web's code writes (toast, email, activity): banner true/true/true, Activity false/false/true, off false/false/false; reads activity ? (toast ? banner : Activity) : off. Open question: Teams' page showed likes as "Activity" for flags that read banner; its `selectedPreset` (3 on the account seen) may weigh in |
| Replies, reminders, channel kinds | later | Chats | the same three flags per kind (`Reply`, `ReplyToReply`, `Reminder`, `Visible_Channel*`) |
| Meeting start notifications, join bar | yes (have meeting reminders) | Agenda | probe |
| Meeting chat notifications (accepted / tentative) | later | Agenda | probe |
| Calendar: new invites, forwarded meetings | later | Agenda | probe |
| Do not disturb: priority contacts, DND while sharing | later | General | probe |
| Blocked contacts | later | Chats | probe |
| Call forwarding, ring time, voicemail greeting | later (audio calls first) | Calls, when there is one | probe |
| Devices: speaker, mic, camera | yes, when calls land in the GUI | Calls | local (the system's devices) |
| Language, date and time format | yes (have the language) | General | Microsoft 365's own: probe |
| Translation (into, never for, how) | later | Chats | probe |
| Theme, skin tone | theme local; skin tone yes | Appearance | probe for the skin tone |
| App bar, Copilot, app permissions, sign language, TTY, captions | no | | |

## Outlook

| Setting | Keep? | Where | API |
|---|---|---|---|
| Automatic replies (on, period, inside / outside text) | **yes, first** | E-mail | read: GetMailboxAutoReplyConfiguration (`Options`: AutoReplyState 0/1/2, StartTime, EndTime, ExternalAudience 0/1/2, Internal/ExternalMessage); write: SetMailboxAutoReplyConfiguration `{"Options": {…}}`, same names; Outlook keeps the messages wrapped in `<html><body>` |
| Signatures (list, default for new and replies) | yes (we have one) | E-mail | probe: Outlook's roaming signatures |
| Categories (names, colours) | **yes** | E-mail and Agenda | read: GetOwaUserConfiguration's MasterCategoryList (Name, Color preset 0–24, Id); write: REST `api/v2.0/me/MasterCategories` (POST, PATCH Color, DELETE). The name stays as made (a PATCH of DisplayName answers 200 and keeps the old) |
| Rules (list, on/off, order, a new one: condition, action, exception) | **yes** | E-mail | read: GetInboxRule (UseServerRulesLoader): Name, Enabled, Priority, Identity.RawIdentity, Description (an object: RuleDescriptionIf + ConditionDescriptions, …TakeActions + ActionDescriptions, …ExceptIf + ExceptionDescriptions); write: Enable/Disable/RemoveInboxRule `{"Identity": {DisplayName, RawIdentity}}`, SetInboxRule `{"InboxRule": {__type, Identity, Priority}}` to move; NewInboxRule `{"InboxRule": {…}}` makes one (first, and on whatever Enabled says) but the app doesn't make rules yet |
| Junk: standard / strict, safe and blocked senders | yes | E-mail | read: GetMailboxJunkEmailConfiguration; write: SetMailboxJunkEmailConfiguration (Enabled, TrustedListsOnly, ContactsTrusted, whole lists TrustedSendersAndDomains / BlockedSendersAndDomains) |
| Focused inbox | later | E-mail | read: UserOptions.IsFocusedInboxEnabled; write: SetMailboxMessageConfiguration IsFocusedInboxEnabled |
| Conversation view (by conversation / not), newest on top | yes | E-mail | read: UserOptions.ConversationSortOrder; write: ConversationSortOrder 5 (newest on top) / 9 |
| Mark as read (at once / after N s / never) | yes | E-mail | read: UserOptions.PreviewMarkAsRead, MarkAsReadDelaytime; write: PreviewMarkAsReadBehavior 0 delayed / 1 on selection / 2 never, PreviewMarkAsReadDelaytime |
| Read receipts (ask / always / never) | yes | E-mail | read: UserOptions.ReadReceipt; write: ReadReceiptResponse 0 ask / 1 always / 2 never |
| After moving or deleting: next / previous / none | yes | E-mail | read: UserOptions.NextSelection; write: AfterMoveOrDeleteBehavior 0 previous / 1 next / 2 list |
| Always show Cc / From, default format and font | later | E-mail | probe |
| Reply or reply all by default | yes | E-mail | probe |
| Undo send (seconds) | yes, it is ours to do | E-mail | Outlook's is UserOptions.MailSendUndoInterval (write: MailSendUndoInterval, 0–10); we hold the send ourselves |
| Quick actions on hover (which ones) | yes | E-mail | probe (or local) |
| Missing attachment warning | yes | E-mail | local check, Outlook's flag if there is one |
| Templates, quick parts | later | E-mail | probe |
| Storage per folder, empty a folder | yes, next to our own room | E-mail | read: FindFolder with PR_MESSAGE_SIZE_EXTENDED (0x0E08, Long) per folder; the mailbox's used and quota in GetOwaUserConfiguration's SessionSettings (QuotaUsed, QuotaSend, QuotaWarning). Emptying a folder: not yet |
| Forwarding to another address | no (outward, risky) | | |
| Retention policies (read only) | later, as a hint | E-mail | probe |
| Calendar: first day of week, time scale, week numbers | yes | Agenda | read: GetMailboxCalendarConfiguration (WeekStartDay, TimeIncrement, ShowWeekNumbers) |
| Default reminder, online meeting on every event | yes | Agenda | read: same (DefaultReminderTime, AddOnlineMeetingToAllEvents, DefaultMeetingDuration); write: SetMailboxCalendarConfiguration, the same names. AddOnlineMeetingToAllEvents can be the organization's: "insufficient permissions" |
| Invites: delete after answering, auto-decline conflicts, show declined | yes | Agenda | read and write: Get/SetMailboxCalendarConfiguration DeleteMeetingRequestOnRespond, AutoDeclineWhenBusy, PreserveDeclinedMeetings (each flipped and put back live) |
| Working hours and location per day | yes | Agenda | read: same (WorkingHoursStartTime/EndTime in minutes, WorkDays bits from Sunday) |
| Time zones (extra ones) | later | Agenda | probe |
| Weather | no | | |
| Events from e-mail, shared / published calendars, Bookings, other accounts | no | | |
| People: first name or last name first | later | General | probe |
| POP/IMAP, distribution groups, Copilot, search history, classic look | no | | |

## How Outlook's settings are read

`outlook_settings::read` (crates/ttuyrmsh-teams) asks five `service.svc`
actions at once, as Outlook web does when its options open:
GetOwaUserConfiguration (`{}`: UserOptions and MasterCategoryList),
GetMailboxAutoReplyConfiguration, GetInboxRule,
GetMailboxJunkEmailConfiguration and GetMailboxCalendarConfiguration.
These take their fields beside the Header, not in a Body (`owa::ask`).
Outlook answers them with a 500 (`x-owa-error: ExAssertException`) to a
client without a browser's User-Agent: use `chatsvc::http_client()`.
Settings shows them under E-mail and Agenda.

## How they are written

`outlook_settings::set` takes our names and calls
SetMailboxMessageConfiguration (how mail is read) or
SetMailboxCalendarConfiguration (the calendar's options) with
`{"Options": {…}}`, only the fields that change. Outlook takes all of them
or none: one field the organization keeps fails the call. Categories have
no `service.svc` door that answers (UpdateMasterCategoryList fails with a
NullReferenceException in every shape tried); they go through the REST
API with the same token. Each write was tried on a real account and put
back (2026-12-22): automatic replies scheduled years ahead (nothing
sent), a test rule made, moved and deleted, a test address blocked and
taken out. New rules are made with NewInboxRule (`outlook_settings::new_rule`):
`{"InboxRule": {"__type": "InboxRule:#Exchange", "Name", "From": [{Address,
SmtpAddress, DisplayName, RoutingType: "SMTP", AddressOrigin: 3}],
"SubjectContainsWords", "SubjectOrBodyContainsWords", "MoveToFolder":
{RawIdentity: the folder's id, DisplayName}, "MarkAsRead", "ApplyCategory",
"DeleteMessage", "StopProcessingRules"}}`, the shapes the existing rules
come back in. Outlook puts a new rule first and on (it ignores `Enabled`),
and adds "stop processing" to one that deletes. Forwarding is left out on
purpose: it sends your mail out.

## Order

1. Read them before we write them: each "probe" first becomes a read
   (shown, not yet editable). Done for Outlook (above); Teams next.
   Written from here: all of Outlook's above, rules included.
2. Automatic replies, categories, rules: the three people miss most when
   they live outside Outlook.
3. The mail reading options (mark as read, conversation view, after a
   move), because our own list and pane follow them.
4. Teams: read receipts, previews, density and the notifications'
   general options and three kinds (chat, @mentions, reactions) are synced (`teams_settings`, crates/ttuyrmsh-teams).
   The chat service lets only 10 reads of the properties in 30 minutes
   (HTTP 429 `10Per30Minutes`; writes are not counted): a write uses the
   last read when it is under five minutes old.
5. Agenda options.

Changes made on the platform reach us when the section opens and on the
usual refresh; there is no push for settings that we know of (probe).
