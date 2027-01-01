# Rustmotes 0.1.5

**Horizon Nightly:** January 1, 2027, `0632bb989214233e82dcd837950a521c15d97d02` (Minecraft 26.4.1). This is one consolidated release after registry version 0.1.4. It includes the 0.1.4-bugfix1 changes as well as the new fixes below.

### New in 0.1.5
- Fixed a brief mismatch in Opus audio when joining a playing emote or resuming at its loop point. The decoder now uses 160 ms of prior audio to restore its state, instead of 80 ms. Seeking in a long file still requires only a bounded amount of work. A built-in synthetic-noise regression checks the result without requiring external audio.
- Fixed the cropped Rock Paper Scissors icon in the wheel and emote list. The mod now draws the full sprite regardless of its pixel resolution, including replacement resource-pack art.
- Rebuilt against the January 1 Horizon SDK and refreshed the package compatibility data. The mod ID, Emotecraft wire protocol, controls, save format and custom-emote folder remain unchanged.

### Also included since 0.1.4

**Emote playback and networking**
- A locally played replacement no longer causes stop messages for the wrong emote. Stops target the last emote the server actually received, can retry when needed, and a delayed server echo no longer revives a stopped emote. Forced server emotes retain their intended behavior.
- A returning or replaced entity no longer inherits a stale sound emitter. Entity-bound playback caches are cleared when a player disappears. Long-detached remote looping emotes eventually expire instead of retaining animation/texture state indefinitely.
- Duplicate built-in, file and server emotes with the same UUID are resolved consistently. Local/built-in copies take precedence; the server offer becomes visible again when a conflicting local file is removed.

**Animation import, models and performance**
- Reject malformed animation durations, keyframe times, and inverted or out-of-range begin/end/loop positions instead of playing a broken timeline. Fractional PlayerAnimator keyframes retain the correct chronological order even when input is shuffled.
- Preserve handedness under reflected parent transforms, handle flattened transforms without introducing an invalid rotation, and cap the nesting of long operator/postfix expression chains.
- Bound work and memory before sampling long animations for network transmission. The simplifier preserves discontinuous/step poses and only fits segments that remain within its sample-error tolerance.

**Library and menu**
- Discover directories and reload custom files incrementally rather than walking the full library while opening settings. Pagination continues through short pages; an incomplete scan no longer erases the last valid library.
- Release unused custom icon textures while preserving those referenced by visible entries, active scans or pending server offers. A damaged optional server icon no longer discards an otherwise valid emote.
- Process the first terminal wheel action only once when multiple input events arrive before a tick. Removed entries can no longer be assigned or played from a stale selection. A pending close/play cannot grab the cursor from a different game screen; pending library saves are preserved on world transitions.

**Audio and file handling**
- Avoid 32-bit overflow in the WASM bitrate check when importing larger valid Opus files; the existing size and bitrate limits still apply. Reject overflowing wire-format varints while preserving valid signed values.

**Install:** replace the old Rustmotes package with `rustmotes-0.1.5.hmod` in the instance’s `horizon-mods/` directory and enable Rustmotes. Do not leave the old HMOD installed alongside it. Existing wheel assignments and custom emotes can be kept.
