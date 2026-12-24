# Integration of the lanes

All lanes are merged into `integrate-0.2.0`, and the wishes that they had for each other were checked against the code on 2026-12-24.
Done: names in place, recents, stars and folders on the pages of things; shortcuts of three keys; tags of a project; bulk actions; deleted
surveys and early access features stay restorable; the logs of a person; links from recordings and errors to traces; "Quick start"; the dialog for a new project;
`channel-type`; the wide dialogs; the looks of SQL charts (both patches are applied and gone).

Decided:

- New automatic mails are off until somebody switches them on. Only mails about mentions are on, since somebody has to write one.
- The SQL editor has no star and no folder, as in PostHog.
- `s` in a recording takes a picture, as in PostHog, so `s q l` does not work there.

Open, and small:

- Pictures of text tiles that no tile uses any more are not removed. A project can have 1,000.
- Insights made for an alert on logs are recognised by their description. Whoever changes it brings the insight back into the list.

Everything else that is not fully done is in [LEFT.md](../LEFT.md).
