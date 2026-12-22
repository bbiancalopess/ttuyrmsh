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
| Show message previews in the list | yes (have it, local) | Chats | probe: Teams keeps it per user, not per device |
| Message density (comfy / compact) | yes (have it, local) | Chats | probe |
| Open a chat at the last read / newest message | yes | Chats | probe |
| Enter sends / Enter is a new line | yes | Chats | probe |
| Read receipts | yes | Chats | probe: a user property in chat service |
| Suggested replies | no | | |
| Chats and channels combined / separate | later (we have sections) | | |
| Mute all notifications except calls and meetings | yes | General | probe: notification settings |
| Message preview in notifications | yes (have it, local) | Chats | probe |
| Chat message / @mention / reactions / reminders notifications (banner, activity, off) | yes, the four as one choice each | Chats | probe |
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
| Automatic replies (on, period, inside / outside text) | **yes, first** | E-mail | OWA service.svc GetUserOofSettings / SetUserOofSettings: probe the shape |
| Signatures (list, default for new and replies) | yes (we have one) | E-mail | probe: Outlook's roaming signatures |
| Categories (names, colours) | **yes** | E-mail and Agenda | probe: the master category list |
| Rules (list, on/off, order, a new one: condition, action, exception) | **yes** | E-mail | probe: inbox rules |
| Junk: standard / strict, safe and blocked senders | yes | E-mail | probe |
| Focused inbox | later | E-mail | probe |
| Conversation view (by conversation / not), newest on top | yes | E-mail | probe: user options |
| Mark as read (at once / after N s / never) | yes | E-mail | probe: user options |
| Read receipts (ask / always / never) | yes | E-mail | probe: user options |
| After moving or deleting: next / previous / none | yes | E-mail | probe: user options |
| Always show Cc / From, default format and font | later | E-mail | probe |
| Reply or reply all by default | yes | E-mail | probe |
| Undo send (seconds) | yes, it is ours to do | E-mail | local (we hold the send) |
| Quick actions on hover (which ones) | yes | E-mail | probe (or local) |
| Missing attachment warning | yes | E-mail | local check, Outlook's flag if there is one |
| Templates, quick parts | later | E-mail | probe |
| Storage per folder, empty a folder | yes, next to our own room | E-mail | probe: folder sizes |
| Forwarding to another address | no (outward, risky) | | |
| Retention policies (read only) | later, as a hint | E-mail | probe |
| Calendar: first day of week, time scale, week numbers | yes | Agenda | probe: calendar options |
| Default reminder, online meeting on every event | yes | Agenda | probe |
| Invites: delete after answering, auto-decline conflicts, show declined | yes | Agenda | probe |
| Working hours and location per day | yes | Agenda | probe |
| Time zones (extra ones) | later | Agenda | probe |
| Weather | no | | |
| Events from e-mail, shared / published calendars, Bookings, other accounts | no | | |
| People: first name or last name first | later | General | probe |
| POP/IMAP, distribution groups, Copilot, search history, classic look | no | | |

## Order

1. Read them before we write them: each "probe" first becomes a read
   in the cache (shown, not yet editable).
2. Automatic replies, categories, rules: the three people miss most when
   they live outside Outlook.
3. The mail reading options (mark as read, conversation view, after a
   move), because our own list and pane follow them.
4. Teams: read receipts, Enter to send, the notification choices.
5. Agenda options.

Changes made on the platform reach us when the section opens and on the
usual refresh; there is no push for settings that we know of (probe).
