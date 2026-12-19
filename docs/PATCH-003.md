# Patch 003 — Adaptive interface themes and clearer workflow

Commit: `fix(ui): unify Fluent themes and improve photo sorting layout`

## Changes (EN)

- Fix white-on-white controls under Windows dark mode by using the same Fluent palette for custom panels, text, table rows, selection and progress as for standard Slint widgets.
- Add System, Light and Dark appearance modes; persist the choice in existing settings.json without modifying unrelated settings.
- Keep existing settings files compatible; missing theme values default to System.
- Improve folder selection, separate photo analysis from copy/move operations, and make primary actions and the preview/history panel easier to find.
- Hide the move confirmation and custom-category form until needed. Preserve safe copy as the default and require explicit move confirmation.
- Add a Rust test for legacy configuration and theme persistence.

## Apply

Extract into the existing PhotoSort AI source repository after patches 001 and 002. Commit and push. Replace the portable application's files after a successful build; preserve its data directory and portable.flag.

## Manual verification

1. Launch the portable build under Windows dark mode, using an existing settings.json without a theme field. Check the labels, browse buttons, path fields, checkboxes and list.
2. Switch Light > Dark > System. Verify controls and panels change together; restart and verify the saved theme.
3. Test both languages, resize the window, test normal and increased Windows display scaling.
4. Select two separate test directories, analyze, select a row, change its category, open history and copy. Verify move confirmation remains required.
5. Under System mode, restart the app after changing the Windows appearance to re-read it.

The source checks and archive integrity pass. Rust/Slint compilation and actual Windows rendering of this patch have not been executed in the preparation environment. Windows title-bar appearance remains controlled by the OS.
