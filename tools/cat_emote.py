"""Writes src/emotes/cat.json. Run from the repository's top folder.

Every channel is keyed only where it turns around, and eased with a sine, so nothing stops or
snaps halfway. Elbows and the head trail the arms by a few ticks.
"""
import json, math

IN = 24     # ticks to ease into the first pose
ROUND = 320 # one loop, 16 seconds
KNEAD = 48  # one paw down and up again
WASH = 40   # one stroke over the face and back
keys = {}

def key(part, channel, tick, value):
    keys.setdefault((part, channel), []).append((tick, value))

def arm(side, tick, pitch, yaw, bend, roll=0):
    s = 1 if side == "right" else -1
    key(side + "Arm", "pitch", tick, pitch)
    key(side + "Arm", "yaw", tick, s * yaw)
    key(side + "Arm", "roll", tick, s * roll)
    key(side + "Arm", "bend", tick + 3, bend)

def head(tick, pitch, yaw, roll):
    for channel, value in (("pitch", pitch), ("yaw", yaw), ("roll", roll)):
        key("head", channel, tick + 4, value)

UP, DOWN = (-62, -22, -100), (-44, -20, -60)

# It kneads: three slow rounds, one paw after the other.
for i in range(3):
    t = i * KNEAD
    arm("right", t, *UP); arm("right", t + KNEAD // 2, *DOWN)
    arm("left", t, *DOWN); arm("left", t + KNEAD // 2, *UP)
    head(t, 5, 0, -7); head(t + KNEAD // 2, 5, 0, 7)
    key("body", "yaw", t, -3); key("body", "yaw", t + KNEAD // 2, 3)

# It washes its face with the right paw while the left one sinks.
start = 3 * KNEAD + 20
arm("left", start, -28, -8, -44)
for i in range(2):
    t = start + i * WASH
    arm("right", t, -104, -40, -90); arm("right", t + WASH // 2, -80, -34, -112)
    head(t, 12, -7, 12); head(t + WASH // 2, 18, -11, 17)
key("body", "yaw", start + WASH, -5)
arm("left", start + WASH, -32, -8, -50)

# It stretches its neck and meows.
meow = start + 2 * WASH + 24
arm("right", meow, -14, -2, -26, 6); arm("left", meow, -14, -2, -26, 6)
head(meow, -24, 0, 0)
key("body", "yaw", meow + 4, 0)
assert meow + 40 <= ROUND, meow

# "degrees" is not for bends: those are always in radians.
moves = []
fastest = 0
for (part, channel), points in keys.items():
    points.sort()
    if points[0][0] > 0:
        # Easing in ends at beginTick, so every channel has to be in place by then.
        points.insert(0, (0, points[0][1]))
    assert points[-1][0] < ROUND
    ring = points + [(points[0][0] + ROUND, points[0][1])]
    for (a, v), (b, w) in zip(ring, ring[1:]):
        speed = math.pi / 2 * abs(w - v) / (b - a) * 20
        if speed > fastest:
            fastest, where = speed, (part, channel, a)
    moves += [{"tick": IN + t, "easing": "EASEINOUTSINE", "turn": 0, part: {channel: round(math.radians(v), 4) if channel == "bend" else v}} for t, v in points]
moves.sort(key=lambda m: m["tick"])
print(f"fastest turn: {fastest:.0f} degrees a second, {where}")
json.dump({
    "version": 3,
    "name": {"translate": "rustmotes.emote.cat.name"},
    "author": "Rustmotes",
    "description": {"translate": "rustmotes.emote.cat.description"},
    "uuid": "ca7ca7ca-0000-4e0e-8e0e-c47c47c47c47",
    # The game goes back to the tick before returnTick.
    "emote": {"isLoop": "true", "returnTick": IN + 1, "beginTick": IN, "endTick": IN + ROUND,
              "stopTick": IN + ROUND, "degrees": True, "moves": moves},
}, open("src/emotes/cat.json", "w"), indent=1)
