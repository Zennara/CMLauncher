# Player release notes

Use one Markdown body for the public GitHub release and Discord. Compare the
two shipping revisions and check the package contents. Show the raw Markdown
to the release owner for review before publishing. Keep the approved wording.

```markdown
You can now navigate the launcher with a controller.
> **Linux & SteamOS:** Update the launcher before installing CMZ Redux v0.5.0-alpha.

## Full Changelog
### Controller Support
- Press **Start** to play the selected installation.
### Bug Fixes
- Fixed **B** changing tabs when closing an editor.
```

Lead with one short sentence about what players can do. Omit the quote when
there is no required action or compatibility warning. Flag breaking changes
in the quote. Keep one blank line before the full changelog and none between
headings and bullets. Use short, related groups. Include default keys when
useful. Put Bug Fixes last. Skip empty sections, development builds, internal
refactors, and dependency changes without a player impact. Resolve every
`[confirm]` before publication.

1. From CMLauncher, run `python .github/actions/release-notes/announce.py --check notes.md`.
   Check the printed text against what shipped. Keep it within 4,096 UTF-16 units.
2. Use the approved file as the GitHub release body with `--notes-file notes.md`.
   Review the draft and verify the assets before publishing. Keep Redux build
   hashes in the release inventory. Link the private source release to its downloads.
3. Check **Announce release** on the public repository after publication. Both
   public repositories pin this action by commit. Update both pins together.
   A manual run validates an existing tag without access to the webhook.
   Edits, drafts and private source releases do not send announcements.

The repository secret `DISCORD_RELEASE_WEBHOOK` contains the Discord webhook
URL including the destination thread query parameter `?thread_id=...`.
Never put it in an example, command line, release body or log. The action
uses the product logo and versioned name. Alpha is yellow, beta orange,
RC red and stable blue. The embed contains only the release body and color.

A failed notification does not undo publication. If the commit status
`discord/release/<tag>` is pending, inspect the thread first. Mark that
status successful if delivered. Only if absent, set the same status to
error on the same tagged commit and rerun the original publication job.
A successful status prevents a second send. If the release body has since
changed, the original job will stop for review.

Run `python -m unittest discover -s .github/actions/release-notes` for offline checks.
