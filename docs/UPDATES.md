# Updates

Installed apps get their updates from the branch `updates` of this repository. Each release is a folder,
`stable/<App>/<version>/` for ARM64 and `stable/<App>/<version>-x64/` for x64. The update lists name the newest
version of every app and the SHA-256 of each file: `stable/manifest.json` for ARM64, `stable/manifest-x64.json` for
x64. The lists carry an Ed25519 signature, and an app installs nothing that isn't in a list signed with the key whose
public half is `apps/galaxy-update/keys/update_public.key`. Being able to push here isn't enough to update anyone's PC.

`<list>.signed` is what the apps read: the signature and the list in one file. GitHub's servers keep files for about
five minutes, so a new version shows up a little later.

## Publishing a round

The signing key stays on the owner's PC, so building and signing are separate steps.

1. **Build and prepare**, on the build machine:

       tools/build-all.sh x64 && tools/build-all.sh arm64
       git worktree add ../updates updates
       tools/make-updates.sh ../updates [notes file]

   This adds new versions and writes `<list>.pending`, which the apps don't read. It ends with a check number. Commit
   and push the branch.
2. **Sign**, on the PC with the key: open Cosmos Update. The card "For you to sign" shows what changes. If its check
   number is the one from step 1, press **Sign and copy**. The copied line holds signatures and nothing secret.
   In a terminal: `GalaxyUpdate --sign-updates` shows the same, `GalaxyUpdate --sign-updates <check number>` signs.
3. **Finish**, on the build machine:

       target/host/<host>/release/GalaxyUpdate --finish "<the line>" --into ../updates

   It checks the signatures and every file, puts the lists in place and removes versions older than the previous one.
   Commit and push. That push is the moment the update is out.

A published version never changes: raise the version instead. Look through every push with
`tools/private_details.py` first, because it's public at once. GitHub refuses files of 100 MB and more.

## Your own copy of the suite

Build with your own repository and key:

    COSMOS_UPDATE_GITHUB=owner/name COSMOS_UPDATE_KEY=/path/to/update_public.key tools/build-all.sh x64

A web server of your own works too: see
[INTEGRATION.md](../apps/galaxy-update/INTEGRATION.md#your-own-update-server).
