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
- Add your own emotes: Emotecraft files (`.json`, `.emotecraft`) and Blockbench animations. Put them in the
  folder that **Open Emotes Folder** shows you.
- `/emotes-client play <name>` and `/emotes-client stop` work too.

## What it can't do yet

- Emote music isn't played. An emote's song is still passed on, so Java players hear it.
- Emotes with extra 3D models play without the models.
- Very old servers (before Emotecraft 3.3) use an older animation format that Rustmotes doesn't read.
- Emotes don't move held items, capes or elytra by themselves. Those follow the body.

## Building

`cargo horizon-mod build --wasm` writes `target/horizon-mod/rustmotes.hmod`.

## Credits

Emotecraft is by KosmX and is maintained by dima_dencep and ZigyTheBird. The emotes it comes with are by Kale Ko, KosmX,
ZigyTheBird, BoBkiNN and others. Rustmotes isn't made by the Emotecraft team.

Rustmotes is under the GNU General Public License, version 3. [NOTICES.md](NOTICES.md) lists what it builds on.
