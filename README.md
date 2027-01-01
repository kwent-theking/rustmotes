# Rustmotes

Rustmotes is a mod that supports Emotecraft. Play emotes in [Horizon](https://github.com/horizon-rust/horizon),
and see the emotes of everyone else on servers that have Emotecraft, whether they play on Horizon or on Java.

## What it does

- Open the emote wheel with **N** and pick an emote. Your camera turns so you can watch it.
  (Horizon's own emotes are on **B**. You can change both keys in Controls.)
- It comes with Emotecraft's 15 emotes and one of its own: Cat.
- Give any emote its own key, or change the wheel, under **All Emotes**, then **Config Emotes**.
- When you join a server, Rustmotes tells you if it has Emotecraft. If it does, everyone with Rustmotes or
  Emotecraft sees your emotes, and you see theirs. The server needs nothing new: its normal Emotecraft
  plugin or mod is enough.
- On servers without Emotecraft your emotes still work, but only you see them.
- Emotes play their music. Everyone near you hears it, and you hear theirs. Two settings change how loud it is.
- Emotes can bring their own 3D models and move the items in your hands.
- Add your own emotes: Emotecraft files (`.json`, `.emotecraft`) and Blockbench animations. Put them in the
  folder that **Open Emotes Folder** shows you. For music, put an `.opus` file with the same name beside the emote.
- **Find Emotes Online**, under **All Emotes**, opens Emotecraft's library in your browser. Download an emote there
  and put it in the same folder.
- Servers with an older Emotecraft work too, back to its first animation format.
- `/emotes-client play <name>` and `/emotes-client stop` work too.

## Good to know

- Songs aren't included with the emotes that have one in Emotecraft. You still hear them when a Java player plays them.
- Songs that are too long to send play only for you. A server takes about 30 KB from a player at once.
- Capes and elytra follow the body, but emotes don't move them by themselves.

## Nightly compatibility

**Rustmotes 0.1.5** targets Horizon's 1 January 2027 Nightly,
`0632bb989214233e82dcd837950a521c15d97d02` (Minecraft 26.4.1). Install the Jan 1 `.hmod` in
`horizon-mods/` in place of the previous Rustmotes package; do not keep two copies.
The mod ID, configuration format and network protocol are unchanged. Joining an
already-playing emote or looping its Opus audio now gives the decoder slightly more
history to avoid a brief sound mismatch; this does not decode from the start of a long file.
The wheel and emote list now display the full Rock Paper Scissors icon instead of its top-left quarter.

Rustmotes restores your camera if you leave mid-emote,
ignores accidental clicks while the wheel opens, and clears the cached entity when a remote
player disappears so their emote isn't drawn or heard on an unrelated player.

This release also fixes scaled bone rotations, stretched held items, body/limb transitions, hold-last-frame animations,
mirrored skin previews, and the order of imported time keyframes. It also keeps compact
settings controls separate, avoids selecting stale entries after page/scroll changes, and
refreshes edited icons when rescanning the emote library. It also keeps the wheel instructions
from covering the keybind controls with longer translations at the minimum GUI size.

## Fixes carried over from 0.1.4-bugfix1

- Hardened imported animation timing, reflected and flattened parent transforms, and Molang
  expressions; kept large/discontinuous emotes from stalling or losing step poses during packet
  simplification.
- Corrected synchronization of local-only emote replacements, retired long-detached remote
  players, and refreshed spatial audio on replaced entity handles.
- Incrementally rescanned emote libraries, resolved local/server UUID conflicts, reclaimed
  unused icon textures, and preserved pending selections and cursor state across UI transitions.
- Fixed WASM32 audio bitrate arithmetic and optional icon / malformed varint parsing.

See [the full 0.1.5 release notes](https://github.com/kwent1/rustmotes/blob/v0.1.5/CHANGELOG.md) for all fixes since 0.1.4.

## Building

`cargo horizon-mod build --wasm` writes `target/horizon-mod/rustmotes.hmod`.

## Credits

Emotecraft is by KosmX and is maintained by dima_dencep and ZigyTheBird. The emotes it comes with are by Kale Ko, KosmX,
ZigyTheBird, BoBkiNN and others. Rustmotes isn't made by the Emotecraft team.

Rustmotes is under the GNU General Public License, version 3. [NOTICES.md](NOTICES.md) lists what it builds on.
