"""The clips of SD Unity-chan. Each is a function from seconds to a Pose (see posing.py)."""
import math
from dataclasses import dataclass
from typing import Callable

from mathutils import Quaternion, Vector

from posing import IDLE, NONE, euler, smooth

SMILE = {"MTH_sml2Shape": 0.7, "MTH_iShape": 0.7, "MTH_smlShape": 0.3, "BLW_smlShape": 0.8, "EYE_smlShape": 0.15}
BEAM = {"MTH_sml2Shape": 1.0, "MTH_iShape": 0.9, "BLW_smlShape": 1.0, "EYE_smlShape": 0.2}
JOY = {"MTH_sml2Shape": 1.0, "MTH_iShape": 0.7, "BLW_smlShape": 1.0, "EYE_smlShape": 1.0}
# "brows" darkens them; BLW_bold, CHK_puff, MTH_frown, _pout, _gasp, _nap and EYE_nap are made in render.py.
ASLEEP = {"EYE_napShape": 1.0, "BLW_rlxShape": 1.0, "BLW_boldShape": .4, "brows": 3.5, "MTH_napShape": 1.2,
          "MTH_sml2Shape": .3, "MTH_iShape": .3, "blush": .8}
CROSS = {"EYE_angShape": 2.0, "BLW_angShape": 1.6, "BLW_boldShape": 1.0, "brows": 4.0, "MTH_frownShape": 1.3,
         "CHK_puffShape": 1.6}
HMPH = {"EYE_blkShape": 1.0, "BLW_angShape": 1.6, "BLW_boldShape": 1.0, "brows": 4.0, "MTH_poutShape": 1.2, "CHK_puffShape": 1.5}
GASP = {"EYE_supShape": 1.0, "BLW_supShape": 1.0, "MTH_dropShape": 1.0, "MTH_aShape": 0.6}
DISMAY = {"EYE_supShape": 1.0, "BLW_sadShape": 1.2, "BLW_boldShape": .7, "brows": 3.0, "MTH_gaspShape": 1.0}

HEAD, NECK, CHEST = "Character1_Head", "Character1_Neck", "Character1_Spine2"
SPINE, SPINE1, HIPS = "Character1_Spine", "Character1_Spine1", "Character1_Hips"
FEET = Vector((4.5, 4.5, 0))  # between her feet when idle: the anchor
TURN = 2 * math.pi
AWAY = Vector((math.sin(math.radians(30)), math.cos(math.radians(30)), 0))  # from the viewer

ON = (0, 0, 0, 0, 0)  # the headphones on her ears (Pose.phones)


@dataclass
class Clip:
    frames: int
    fps: float
    loop: bool
    pose: Callable
    hair: bool = True      # simulate hair and ribbons; False keeps the included motion's
    settle: int = 0        # last frames in which loose hair eases into the idle pose, or that of `joins`
    start: int = 0         # first frames in which it eases out of that of `joins`
    rests: tuple = ()      # (first, last) frames in which loose hair hangs still: equal poses, equal pictures
    petting: int = 0       # px the head box reaches further right, where her front hair leaves it
    joins: object = None   # the clip whose first picture follows this one's last
    grip: Callable = None  # world point used as anchor instead of the floor under her
    stride: bool = False
    hold: tuple = None     # (first, end) frames that repeat for as long as it lasts; the poses at both are equal


def pulse(t, start, rise, hold, fall):
    """0, eased up to 1, held, eased back to 0."""
    return smooth((t - start) / rise) * (1 - smooth((t - start - rise - hold) / fall))


def make(body):
    motion = body.motion
    idle0 = motion(10)
    idle0.face = dict(SMILE)
    IDLE["pose"] = idle0

    # --- building blocks ---

    def about(axis, degrees):
        return Quaternion(axis, math.radians(degrees))

    def add(pose, bone, *angles):
        pose.bones[bone] = euler(*angles) @ pose.bones[bone]

    def replant(pose):
        for s, foot in pose.feet.items():
            body.step(pose, s, *foot)

    def face_to(pose, degrees):
        """Turn all of her about the floor point under her."""
        turn = euler(z=degrees)
        pose.root = FEET + turn @ (pose.root - FEET)
        pose.turn = turn @ pose.turn
        pose.feet = {s: (FEET + turn @ (p - FEET), turn @ k, turn @ f) for s, (p, k, f) in pose.feet.items()}
        return pose

    def key(base=None, root=None, turn=None, bones=(), extra=(), feet=(), hands=(), face=None, **more):
        """A key pose. bones: rotations to set; extra: to add; feet: side -> ankle, knee direction,
        foot angles; hands: side -> frame bone or None (world), wrist, elbow direction, hand angles."""
        pose = (base or idle0).copy()
        if root:
            pose.root = Vector(root)
        if turn:
            pose.turn = euler(*turn)
        for bone, angles in dict(bones).items():
            pose.bones[bone] = euler(*angles)
        for bone, angles in dict(extra).items():
            add(pose, bone, *angles)
        if feet is None:
            pose.feet = {}
        for s, (place, knee, angles) in dict(feet or {}).items():
            pose.feet[s] = (Vector(place), Vector(knee), angles if isinstance(angles, Quaternion) else euler(*angles))
        replant(pose)
        for s, (frame, place, elbow, angles) in dict(hands).items():
            where, turns = body.solve(pose)
            if frame:
                target = body.point(where, turns, frame, place)
                elbow = turns[frame] @ Vector(elbow)
            else:
                target, elbow = Vector(place), Vector(elbow)
            body.reach(pose, s, target, elbow, euler(*angles) if angles else None)
        if face is not None:
            pose.face = dict(face)
        for name, value in more.items():
            setattr(pose, name, value)
        return pose

    def hold_hands(pose, reference):
        """Keep the wrists where they are in the reference pose (on the floor, under her cheek)."""
        place, turn = body.solve(reference)
        for s, S in (("L", "Character1_Left"), ("R", "Character1_Right")):
            shoulder, elbow, wrist = (place[S + n] for n in ("Arm", "ForeArm", "Hand"))
            body.reach(pose, s, wrist, elbow - (shoulder + wrist) / 2)

    def finish(function):
        def pose(t):
            result = function(t)
            body.helpers(result)
            return result
        return pose

    def idle_at(t):
        pose = motion(10 + 30 * t % 60)
        for bone, degrees, phase in (("J_L_HairSide_00", 1.2, .10), ("J_L_HairSide_01", 2.0, .22),
                                     ("J_R_HairSide_00", 1.2, .10), ("J_R_HairSide_01", 2.0, .22),
                                     ("J_L_HairFront_00", .8, .12), ("J_R_HairFront_00", .8, .12)):
            add(pose, bone, 0, degrees * (math.sin(TURN * (t / 2 - phase)) + math.sin(TURN * phase)), 0)
        pose.face = dict(SMILE)
        return pose

    # --- standing ---

    def blink(t):
        pose = idle_at(t)
        shut = pulse(t, 8 / 12, 2 / 12, 0.5 / 12, 2.5 / 12)
        pose.face["EYE_blkShape"] = shut
        pose.face["EYE_smlShape"] *= 1 - shut
        return pose

    def look(t):
        pose = idle_at(t)
        def way(now):
            return 28 * pulse(now, .35, .4, .75, .55) - 48 * pulse(now, 1.75, .5, .85, .5)
        gaze, head = way(t + .12), way(t)
        add(pose, NECK, 0, 0, head * .3)
        add(pose, HEAD, -2 * abs(head) / 48, head * .08, head * .7)
        add(pose, CHEST, 0, 0, head * .12)
        for bone in ("bone_eye_L", "bone_eye_R"):
            add(pose, bone, 0, 0, min(max((gaze - head) * .4 + head * .08, -6), 6))
        shut = pulse(t, 1.6, .12, .03, .15)  # people blink on a big turn of the head
        pose.face["EYE_blkShape"] = shut
        return pose

    def walk(t):
        pose = motion(80 + 30 * t % 36)
        pose.face = dict(SMILE)
        add(pose, NECK, 0, 0, -5)
        add(pose, HEAD, 0, 0, -13)  # a glance at the viewer
        return face_to(pose, 34)

    # --- one-shots from standing ---

    raised = key(root=(-.6, -4.5, 39.7), face=BEAM, sleeves=(5, 0), extra={HEAD: (0, -9, 0), CHEST: (0, -5, 6)},
                 bones={"Character1_LeftShoulder": (0, -24, 0)},
                 hands={"L": (CHEST, (28, -8, 30), (1, -.3, -1), (0, -10, 0))})

    def wave(t):
        pose = body.keys([(0, idle0), (.45, raised), (2.0, raised), (2.5, idle0)], t)
        swing = pulse(t, .3, .25, 1.4, .3) * math.sin(TURN * (t - .4) / .45)
        add(pose, "Character1_LeftForeArm", 0, 27 * swing, 0)
        add(pose, "Character1_LeftHand", 0, 12 * swing, 0)
        add(pose, HEAD, 0, 2 * swing, 0)
        return pose

    apart = {s: (p, Vector((.08 if s == "L" else -.12, -1, 0)), f) for s, (p, k, f) in idle0.feet.items()}
    glad = dict(L=(CHEST, (9, -12, 19), (1, 0, -.6), (0, 0, 0)), R=(CHEST, (-9, -12, 19), (-1, 0, -.6), (0, 0, 0)))
    squeeze = key(root=(0, -4.5, 36.5), face=JOY, feet=apart, extra={HEAD: (10, 0, 0), CHEST: (5, 0, 0)}, hands=glad)
    hop = key(root=(0, -4.5, 45), face=JOY, extra={HEAD: (-6, 8, 0), CHEST: (-4, 0, 0)}, hands=glad,
              feet={s: (p + Vector((0, 1, 4)), k, f @ euler(x=20)) for s, (p, k, f) in idle0.feet.items()})
    hop2 = hop.copy()
    add(hop2, HEAD, 0, -16, 0)

    def happy(t):
        return body.keys([(0, idle0), (.3, squeeze), (.5, hop), (.72, squeeze), (.92, hop2), (1.14, squeeze),
                          (1.67, idle0)], t)

    akimbo = dict(L=(HIPS, (16, -1, 6), (1, .6, .2), (0, 0, 0)), R=(HIPS, (-16, -1, 6), (-1, .6, .2), (0, 0, 0)))
    # She turns to the viewer, so that her cross face is seen.
    pout = face_to(key(face=CROSS), -10)
    pout = key(pout, extra={HEAD: (7, 0, -12), CHEST: (6, 0, 0)}, hands=akimbo)
    left = pout.feet["L"]
    stomp = key(pout, root=pout.root + Vector((0, 0, .6)), hands=akimbo, extra={HEAD: (-7, -5, 0), CHEST: (-3, -4, 0)},
                feet={"L": (left[0] + Vector((0, -6, 10)), left[1], left[2] @ euler(x=-12))})
    thump = key(pout, root=pout.root + Vector((0, 0, -1.6)), hands=akimbo, extra={HEAD: (5, 0, 0)})
    sulk = key(pout, extra={HEAD: (0, 5, 0)}, hands=akimbo)
    away = key(pout, face=HMPH, extra={HEAD: (-18, -4, 14), NECK: (0, 0, 4), CHEST: (-9, 0, 3)}, hands=akimbo)

    def annoyed(t):
        pose = body.keys([(0, idle0), (.3, pout), (.48, stomp), (.6, thump), (.78, stomp), (.9, thump), (1.05, sulk),
                          (1.5, sulk), (1.72, away), (2.2, away), (2.67, idle0)], t)
        add(pose, HEAD, 0, 0, 3 * pulse(t, 1.0, .1, .35, .1) * math.sin(TURN * t * 5))  # trembling with it
        return pose

    # --- in the air ---

    grip = Vector((0, 1, 79))  # where her ribbon ears are held together

    dangling = key(turn=(0, 0, 0), feet=None, face=DISMAY, hang=.9, pinch=.4,
                   bones={SPINE: (-4, 0, 0), SPINE1: (-2, 0, 0), CHEST: (4, 0, 0), NECK: (2, 0, 0), HEAD: (6, 0, -6),
                          HIPS: (8, 0, 0), "Character1_LeftShoulder": (0, -22, 0), "Character1_RightShoulder": (0, 22, 0),
                          "Character1_LeftUpLeg": (-52, 6, 0), "Character1_RightUpLeg": (-6, -5, 0),
                          "Character1_LeftLeg": (66, 0, 0), "Character1_RightLeg": (52, 0, 0),
                          "Character1_LeftFoot": (48, 0, 0), "Character1_RightFoot": (52, 0, 0)},
                   hands={"L": (CHEST, (24, -6, 21), (1, .4, -.8), (0, 20, 0)), "R": (CHEST, (-24, -6, 21), (-1, .4, -.8), (0, -20, 0))})
    for s, sign in (("L", 1), ("R", -1)):  # both ears go straight up to the hand, their tips flop out of it
        first, second, third = (f"J_{s}_HeadRibbon_0{i}" for i in range(3))
        rest = body.head[second] - body.head[first]
        dangling.bones[first] = rest.rotation_difference(grip + Vector((1.5 * sign, 0, 0)) - body.head[first])
        rest = body.head[third] - body.head[second]
        dangling.bones[second] = dangling.bones[first].inverted() @ rest.rotation_difference(Vector((.9 * sign, -.3, .1)))
        dangling.bones[third] = euler(0, -60 * sign, 0)

    def held(t):
        """A chain of pendulums: each part further down swings wider and later."""
        phase = TURN * t / 2
        pose = dangling.copy()
        yaw = euler(z=-14 + 5 * math.sin(phase - .8))
        axis = yaw.inverted() @ AWAY
        head, chest, hips, thigh, shin = (a * math.sin(phase - late) for a, late in
                                          ((9, 0), (12, .4), (16, .8), (20, 1.25), (23, 1.7)))
        def swing(bone, degrees):
            pose.bones[bone] = about(axis, degrees) @ pose.bones[bone]
        for bone in (SPINE, SPINE1, CHEST):
            swing(bone, (chest - hips) / 3)
        for bone in (NECK, HEAD):
            swing(bone, (head - chest) / 2)
        for s, sign in (("Left", 1), ("Right", -1)):
            swing(f"Character1_{s}UpLeg", thigh - hips)
            swing(f"Character1_{s}Leg", shin - thigh)
            add(pose, f"Character1_{s}UpLeg", 9 * math.sin(phase + sign * 1.5), 0, 0)
            add(pose, f"Character1_{s}Leg", 12 * math.sin(phase + sign * 1.5 - .9), 0, 0)
            add(pose, f"Character1_{s}Arm", 0, 11 * math.sin(2 * phase + sign * .9), 0)
            add(pose, f"Character1_{s}ForeArm", 0, 9 * math.sin(2 * phase + sign * .9 - .9), 0)
        pose.turn = about(AWAY, hips) @ yaw
        pose.root = Vector((0, 0, 110))
        place, turn = body.solve(pose)
        pose.root += Vector((0, 0, 110)) - body.point(place, turn, HEAD, grip)
        return pose

    top = motion(594)
    top.face = dict(GASP)
    top.root = Vector((4.5, 4.5, 30))
    streaming = motion(203)  # the included jump has her hair flying up as she comes down
    for name in body.order:
        if "Hair" in name or "Ribbon" in name:
            top.bones[name] = streaming.bones[name]
    top.hang = 0

    def fall(t):
        flap = lambda phase: math.sin(TURN * (2 * t - phase))
        pose = top.copy()
        for s, sign in (("Left", 1), ("Right", -1)):
            add(pose, f"Character1_{s}Arm", 0, sign * 9 * flap(0), 0)
            add(pose, f"Character1_{s}ForeArm", 0, sign * 9 * flap(.2), 0)
            add(pose, f"Character1_{s}UpLeg", 8 * flap(0) * sign, 0, 0)
            add(pose, f"Character1_{s}Leg", 10 * flap(.25) * sign, 0, 0)
        for s, sign in (("L", 1), ("R", -1)):
            for i in range(3):
                late = math.sin(TURN * (2 * t - .18 * i - .1 * sign))
                add(pose, f"J_{s}_HairTail_0{i}", 7 * late, 5 * sign * late, 0)
                add(pose, f"J_{s}_HeadRibbon_0{i}", 6 * late, 0, 0)
        return pose

    def land(t):
        pose = motion(min(LAND + 30 * t, 238))
        pose.root.z += 1.2 * (1 - smooth(t / .2))  # her toes touch the floor, not dip into it
        share = smooth((t - .8) / .45)
        pose = body.blend(pose, idle0, share) if share else pose
        shock = 1 - smooth((t - .35) / .4)
        add(pose, HEAD, -22 * pulse(t, 0, .2, .1, .3), 0, 0)
        pose.face = {k: SMILE.get(k, 0) * (1 - shock) for k in SMILE}
        pose.face["EYE_dmgShape"] = pose.face["MTH_dropShape"] = shock
        return pose

    LAND = 203

    # --- getting up ---

    drowsy = {"EYE_blkShape": .6, "BLW_rlxShape": 1.0, "MTH_smlShape": .6}
    yawn = {"EYE_blkShape": 1.0, "BLW_supShape": .8, "MTH_aShape": 1.3}
    kneel = key(root=(4.5, 6, 18.5), turn=(2, 0, 0), feet=None, face=drowsy, hang=.6,
                bones={SPINE: (4, 0, 0), SPINE1: (4, 0, 0), CHEST: (0, 0, 0), NECK: (0, 0, 0), HEAD: (8, 6, -4),
                       HIPS: (0, 0, 0), "Character1_LeftUpLeg": (-74, 6, 0), "Character1_RightUpLeg": (-74, -6, 0),
                       "Character1_LeftLeg": (146, 0, 0), "Character1_RightLeg": (146, 0, 0),
                       "Character1_LeftFoot": (22, 0, 0), "Character1_RightFoot": (22, 0, 0)},
                hands={"L": (CHEST, (12, -9, 1), (1, .5, 0), (0, 0, 0)), "R": (CHEST, (-12, -9, 1), (-1, .5, 0), (0, 0, 0))})
    stretch = key(kneel, face=yawn, sleeves=(5, 4), bones={SPINE: (-4, 0, 0), SPINE1: (-5, 0, 0), CHEST: (-7, 0, 0), HEAD: (-8, -5, 0),
                                           "Character1_LeftShoulder": (0, -24, 0), "Character1_RightShoulder": (0, 24, 0)},
                  hands={"L": (CHEST, (20, -3, 37), (1, -.2, 0), (0, 0, 0)), "R": (CHEST, (-27, 2, 33), (-1, 0, -.2), (0, 0, 0))})
    for pose, angle in ((kneel, 20), (stretch, 14)):
        face_to(pose, angle)
    rise = key(root=(2, -1.5, 27), turn=(16, 0, 0), feet=apart, extra={HEAD: (-10, 0, 0)},
               hands={"L": (None, (17, -9, 21), (1, 1, 0), (0, 0, 0)), "R": (None, (-10, -10, 21), (-1, 1, 0), (0, 0, 0))})

    # --- sleep: dozing off on her folded legs, face to the viewer so that it reads as well as in idle ---

    resting = {}  # where her wrists lie in her lap, set by the first, still pose

    def doze(breath=0.0, nod=0.0, awake=0.0):
        """awake: 0 asleep, 1 head up and shoulders straight."""
        pose = face_to(kneel.copy(), -6)
        pose.face = dict(ASLEEP)
        turns = {SPINE: (6, 0, 0), SPINE1: (6 - 2 * breath, 0, 0), CHEST: (4 - 2.5 * breath, 0, 0),
                 NECK: (4, 5.4 * (1 - awake), -12.6), HEAD: (-2 + 5 * nod - 4 * awake, (12.6 + 2.5 * nod) * (1 - awake), -29.4 + 8 * awake),
                 "Character1_LeftUpLeg": (-74, 0, -10), "Character1_RightUpLeg": (-74, 0, 10),
                 "Character1_LeftShoulder": (0, 6 - 6 * breath, 0), "Character1_RightShoulder": (0, -6 + 6 * breath, 0)}
        for bone, angles in turns.items():
            pose.bones[bone] = euler(*angles)
        place, turn = body.solve(pose)
        for s, sign in (("L", 1), ("R", -1)):
            wrist, elbow = resting.setdefault(s, (body.point(place, turn, CHEST, (9 * sign, -15.5, -1)),
                                                  turn[CHEST] @ Vector((sign, .2, .1))))
            body.reach(pose, s, wrist, elbow, euler())
        return pose

    asleep = doze()

    def sleep(t):
        phase = TURN * t / 4
        pose = doze(math.sin(phase), math.sin(phase - 1.2) + math.sin(1.2))
        for s in "LR":
            add(pose, f"J_{s}_HeadRibbon_01", 3 * math.sin(phase - 1.2), 0, 0)
        return pose

    roused = doze(awake=1)
    roused.face = {"EYE_blkShape": .45, "BLW_rlxShape": 1.0, "MTH_smlShape": .8, "blush": .5}

    def wake(t):
        pose = body.keys([(0, asleep), (.2, asleep), (.85, roused), (1.05, roused), (1.45, stretch), (1.95, stretch),
                          (2.4, rise), (2.85, idle0)], t)
        tremble = pulse(t, 1.4, .1, .3, .2) * math.sin(TURN * t * 5)
        add(pose, CHEST, 0, 1.2 * tremble, 0)
        return pose

    # --- sit: legs folded under her, hands in her lap (legs forward showed bare skin under the skirt) ---

    seat = kneel.copy()
    seat.face = dict(SMILE)
    add(seat, HEAD, -15, -4, -14)

    def sit(t):
        wave = lambda phase, cycles=1: math.sin(TURN * (t / 3 * cycles - phase))
        pose = seat.copy()
        add(pose, SPINE1, 1.0 * wave(0), 0, 0)
        add(pose, CHEST, -1.6 * wave(.05), 0, 0)
        add(pose, HEAD, .8 * wave(.12), 4 * wave(.3), 0)
        hold_hands(pose, seat)
        for s in "LR":
            add(pose, f"J_{s}_HeadRibbon_01", 3 * wave(.35), 0, 0)
        return pose

    # --- sitting down, and what she does while she sits: whole loops of `sit`, or from its first pose and back ---

    seated = sit(0)

    def sitdown(t):
        return body.keys([(0, idle0), (.5, rise), (1.0, seated)], t)

    def sitblink(t):
        pose = sit(t)
        shut = pulse(t, .9, .12, .04, .2) + pulse(t, 1.35, .1, .03, .18)
        pose.face["EYE_blkShape"] = shut
        pose.face["EYE_smlShape"] *= 1 - shut
        return pose

    def sitlook(t):
        pose = sit(t)
        def way(now):
            return 17 * pulse(now, .3, .4, .7, .4) - 32 * pulse(now, 1.45, .45, .45, .5)
        gaze, head = way(t + .12), way(t)
        add(pose, NECK, 0, 0, head * .3)
        add(pose, HEAD, -3 * abs(head) / 32, head * .1, head * .7)
        for bone in ("bone_eye_L", "bone_eye_R"):
            add(pose, bone, 0, 0, min(max((gaze - head) * .4 + head * .08, -6), 6))
        pose.face["EYE_blkShape"] = pulse(t, 1.5, .12, .03, .15)
        return pose

    def sitsway(t):
        """Rocks from side to side, humming with her eyes shut."""
        pose = sit(t % 3)
        share = pulse(t, 0, .7, 4.6, .7)
        sway = share * math.sin(TURN * t / 1.5)
        late = share * math.sin(TURN * (t / 1.5 - .1))
        add(pose, SPINE, 0, 4 * sway, 0)
        add(pose, SPINE1, 0, 4 * sway, 0)
        add(pose, NECK, 0, 2 * late, 0)
        add(pose, HEAD, -3 * share, 7 * late, 0)
        hold_hands(pose, seat)
        bliss = pulse(t, .5, .35, 4.2, .35)
        pose.face = {k: SMILE.get(k, 0) * (1 - bliss) + HUM.get(k, 0) * bliss for k in SMILE | HUM}
        return pose

    HUM = {"EYE_smlShape": 1.0, "BLW_smlShape": 1.0, "MTH_smlShape": .9, "MTH_sml2Shape": .4, "blush": .5}

    # --- small habits, standing ---

    tall = key(root=(0, -4.5, 41.2), face=yawn, sleeves=(5, 4),
               extra={SPINE1: (-4, 0, 0), CHEST: (-6, 0, 0), HEAD: (-9, -5, 0)},
               bones={"Character1_LeftShoulder": (0, -24, 0), "Character1_RightShoulder": (0, 24, 0)},
               feet={s: (p + Vector((0, 0, 2.2)), k, f @ euler(x=16)) for s, (p, k, f) in idle0.feet.items()},
               hands={"L": (CHEST, (20, -3, 37), (1, -.2, 0), (0, 0, 0)), "R": (CHEST, (-27, 2, 33), (-1, 0, -.2), (0, 0, 0))})
    ready = key(root=(0, -4.5, 38), face=drowsy, extra={HEAD: (8, 0, 0), CHEST: (5, 0, 0)}, hands=glad)
    relief = key(root=(0, -4.5, 38.6), face=JOY, extra={HEAD: (6, 4, 0), CHEST: (3, 0, 0)})

    def stretching(t):
        pose = body.keys([(0, idle0), (.4, ready), (.95, tall), (1.75, tall), (2.2, relief), (2.45, relief), (2.83, idle0)], t)
        strain = pulse(t, .9, .15, .5, .25)
        add(pose, CHEST, 0, 1.4 * strain * math.sin(TURN * t * 5), 0)
        add(pose, SPINE, 0, 5 * strain * math.sin(TURN * (t - .95) / 1.1), 0)
        return pose

    gape = {"EYE_blkShape": 1.0, "BLW_supShape": .8, "MTH_aShape": 1.5, "MTH_gaspShape": .5}
    to_mouth = {"R": (CHEST, (-7, -15, 17), (-1, -.1, -.8), (0, 25, 0))}
    inhale = key(face=gape, extra={CHEST: (-5, 0, 0), HEAD: (-9, -4, 0)}, hands=to_mouth)
    exhale = key(root=(0, -4.5, 38.9), face=gape, extra={CHEST: (2, 0, 0), HEAD: (4, -5, 0)}, hands=to_mouth)
    sleepy = key(root=(0, -4.5, 39), face=drowsy, extra={CHEST: (2, 0, 0), HEAD: (5, 3, 0)})

    def yawning(t):
        return body.keys([(0, idle0), (.2, idle0), (.7, inhale), (1.2, inhale), (1.6, exhale), (1.85, sleepy), (2.4, sleepy),
                          (2.83, idle0)], t)

    def comb(out, height, tilt):
        return key(face=SMILE, extra={HEAD: (2, tilt, 8), CHEST: (0, -2, 0), "bone_eye_L": (0, 0, 5), "bone_eye_R": (0, 0, 5)},
                   hands={"L": (CHEST, (out, -13, height), (1, .3, -.8), (0, 20, 0))})
    high, low = comb(11.5, 26, 9), comb(11.5, 11, 5)
    done = key(face=JOY, extra={HEAD: (-3, -6, 0)})

    def preen(t):
        pose = body.keys([(0, idle0), (.45, high), (.95, low), (1.25, high), (1.75, low), (2.1, done), (2.4, done), (2.83, idle0)], t)
        for bone in ("J_L_HairSide_00", "J_L_HairSide_01"):  # it gives way to her hand
            add(pose, bone, 0, -7 * (pulse(t, .4, .15, .35, .2) + pulse(t, 1.2, .15, .35, .2)), 0)
        return pose

    # --- patted: she leans into the hand, for as long as it strokes her ---

    PURR = {"EYE_smlShape": 1.0, "BLW_smlShape": 1.0, "BLW_rlxShape": .4, "MTH_sml2Shape": .9, "MTH_iShape": .3, "blush": .9}
    PAT, NUZZLE = (.5, 1.75), 1.25  # when the stroking repeats, and for how long

    def stroked(base, leaning):
        def pose(t):
            share = pulse(t, 0, PAT[0], NUZZLE, .5)
            result = body.blend(base, leaning, share)
            phase = TURN * (t - PAT[0]) / NUZZLE
            add(result, CHEST, 0, 2 * share * math.sin(phase), 0)
            add(result, NECK, 0, 3 * share * math.sin(phase - .4), 0)
            add(result, HEAD, 2 * share * math.cos(2 * phase), 6 * share * math.sin(phase - .7), 0)
            if not base.feet:
                hold_hands(result, base)
            return result
        return pose

    pat = stroked(idle0, key(root=(0, -4.5, 37.8), face=PURR, extra={HEAD: (11, 0, -5), CHEST: (4, 0, 0)}, hands=glad))
    sitpat = stroked(seated, key(seated, feet=None, face=PURR, extra={HEAD: (11, 0, 0), CHEST: (3, 0, 0)}))

    # --- thinking: a hand at her chin, looking up, for as long as it takes ---

    PONDER = {"BLW_supShape": .6, "BLW_boldShape": .5, "brows": 1.5, "MTH_poutShape": .8}
    MUSE = (.5, 2.5)
    chin = dict(R=(CHEST, (-4, -15.5, 18.5), (-.8, -.2, -1), (0, 15, 0)), L=(CHEST, (0, -13, 9), (1, .2, -.5), (0, 50, 0)))

    def musing(base, wondering):
        def pose(t):
            share = pulse(t, 0, MUSE[0], 2.0, .42)
            result = body.blend(base, wondering, share)
            phase = TURN * (t - MUSE[0]) / 2
            add(result, HEAD, 1.5 * share * math.sin(phase), 3 * share * math.sin(phase), 0)
            for bone in ("bone_eye_L", "bone_eye_R"):
                add(result, bone, 0, 0, 4 * share * math.sin(phase))
            result.face["EYE_blkShape"] = result.face.get("EYE_blkShape", 0) + pulse(t, 1.5, .1, .04, .14)
            return result
        return pose

    upward = {HEAD: (-10, -9, 4), NECK: (-2, 0, 0), "bone_eye_L": (-9, 0, 5), "bone_eye_R": (-9, 0, 5)}
    think = musing(idle0, key(face=PONDER, extra=upward, hands=chin))
    sitthink = musing(seated, key(seated, feet=None, face=PONDER, extra=upward, hands=chin))

    # --- dizzy: everything goes round, then she shakes it off ---

    REEL = {"EYE_supShape": .6, "EYE_blkShape": .35, "BLW_sadShape": 1.2, "BLW_boldShape": .7, "brows": 3.0, "MTH_gaspShape": .7, "blush": .4}
    balance = dict(L=(CHEST, (25, -7, 13), (.6, .4, -1), (0, -35, 0)), R=(CHEST, (-25, -7, 13), (-.6, .4, -1), (0, 35, 0)))
    reeling = key(root=(0, -4.5, 37.3), face=REEL, feet=apart, extra={CHEST: (3, 0, 0), HEAD: (3, 0, 0)}, hands=balance)
    clearing = key(root=(0, -4.5, 38.3), face={"EYE_dmgShape": 1.0, "MTH_poutShape": .8}, extra={HEAD: (6, 0, 0)}, hands=glad)

    def dizzy(t):
        pose = body.keys([(0, idle0), (.3, reeling), (2.35, reeling), (2.6, clearing), (3.05, clearing), (3.42, idle0)], t)
        share = pulse(t, .05, .4, 1.6, .5)
        phase = TURN * t / 1.05
        pose.root += Vector((3.2 * share * math.sin(phase), 1.6 * share * math.cos(phase), 0))
        for bone, size, late in ((SPINE, 4, 0), (CHEST, 5, .3), (NECK, 5, .7), (HEAD, 11, 1.0)):
            add(pose, bone, size * share * math.cos(phase - late), size * share * math.sin(phase - late), 0)
        for bone, late in (("bone_eye_L", 0), ("bone_eye_R", 2.4)):  # each eye on its own way round
            add(pose, bone, 7 * share * math.cos(1.6 * phase - late), 0, 8 * share * math.sin(1.6 * phase - late))
        replant(pose)
        add(pose, HEAD, 0, 0, 17 * pulse(t, 2.5, .12, .35, .15) * math.sin(TURN * (t - 2.5) / .27))
        return pose

    # --- sulk: on her knees with her back half turned, arms folded, cheeks puffed ---

    def grumpy(face, yaw, chin, roll=0, eyes=0, shrug=0, chest=-4):
        """yaw: where her face points, 0 is to her front when idle. chin: degrees up. eyes: to her left."""
        away = 22
        turn = yaw - away
        pose = face_to(kneel.copy(), away - 20)
        angles = {SPINE: (0, 0, 0), SPINE1: (0, 0, 0), CHEST: (chest, 0, turn * .1), NECK: (0, 0, turn * .3),
                  HEAD: (-chin, roll, turn * .6), "bone_eye_L": (0, 0, eyes), "bone_eye_R": (0, 0, eyes),
                  "Character1_LeftShoulder": (0, -shrug, 0), "Character1_RightShoulder": (0, shrug, 0)}
        return key(pose, bones=angles, feet=None, face=face,
                   hands={"L": (CHEST, (-6, -9.5, 12), (1, -.4, -.8), (0, 60, 0)), "R": (CHEST, (5, -12, 12), (-1, -.4, -.8), (0, -70, 0))})

    MOODY = {"EYE_blkShape": .3, "EYE_angShape": .6, "BLW_angShape": 1.1, "BLW_boldShape": 1.0, "brows": 4.0, "MTH_poutShape": 1.2,
             "CHK_puffShape": 2.0, "blush": .7}
    PEEK = MOODY | {"EYE_blkShape": .05}
    SNUB = HMPH | {"BLW_angShape": 1.2, "CHK_puffShape": 2.0, "blush": .7}
    ignoring = grumpy(MOODY, 24, 8, eyes=5)
    corner = grumpy(PEEK, 21, 7, eyes=-12)       # only her eyes come round
    peeking = grumpy(PEEK, -1, -2, roll=3, eyes=-8)
    huffing = grumpy(SNUB | {"CHK_puffShape": 2.4}, 28, 19, roll=-2, shrug=13, chest=-9)
    huffed = grumpy(SNUB | {"CHK_puffShape": .3, "MTH_poutShape": .2, "MTH_oShape": .9}, 27, 6, shrug=-5, chest=2)
    snubbing = grumpy(SNUB, 27, 13)

    def sulking(t):
        # Where she holds a pose the time stands still, so that the pictures are the same to the last bit.
        now = next((start for start, end in ((0, 2.8), (3.0, 3.5), (3.9, 4.9), (5.9, 6.6)) if start <= t <= end), t)
        pose = body.keys([(0, ignoring), (2.8, ignoring), (3.0, corner), (3.5, corner), (3.9, peeking), (4.9, peeking), (5.3, huffing),
                          (5.4, huffing), (5.6, huffed), (5.7, huffed), (5.9, snubbing), (6.6, snubbing), (7.2, ignoring)], now)
        # In four steps, so that breathing in and out share their pictures.
        breath = round(2 - 2 * math.cos(TURN * min(t, 2.4) / 2.4)) / 4
        add(pose, CHEST, -1.8 * breath, 0, 0)
        add(pose, HEAD, 1.2 * breath, 0, 0)
        for s, sign in (("Left", 1), ("Right", -1)):
            add(pose, f"Character1_{s}Shoulder", 0, -4 * sign * breath, 0)
        shut = pulse(t, 1.16, .03, .12, .08) + pulse(t, 4.36, .03, .12, .08)
        pose.face["EYE_blkShape"] += (1 - pose.face["EYE_blkShape"]) * shut
        pose.face["EYE_angShape"] = pose.face.get("EYE_angShape", 0) * (1 - shut)
        return pose

    # --- music: the headphones are at `ON` when they sit on her ears ---

    BEAT, STEP = 8 / 12, 7 / 15  # seconds between two beats of listen and of dance
    BLISS = {"EYE_smlShape": 1.0, "BLW_smlShape": 1.0, "BLW_rlxShape": .3, "MTH_smlShape": .9, "MTH_sml2Shape": .3, "blush": .5}
    groove = key(root=idle0.root + Vector((0, 0, -.7)), phones=ON, extra={HEAD: (2, 0, 0)},
                 hands={"L": (HIPS, (21, -4, 5), (1, .5, .2), (0, -38, 0)), "R": (HIPS, (-21, -4, 5), (-1, .5, .2), (0, 38, 0))})

    def tap(pose, lift):
        """Lower the heel of her left foot, which stands on its toes; the toes stay where they are."""
        place, knee, foot = pose.feet["L"]
        toes = foot @ Vector((0, -3.2, -3.7))
        foot = foot @ euler(x=-lift)
        pose.feet["L"] = (place + toes - foot @ Vector((0, -3.2, -3.7)), knee, foot)

    def listen(t):
        beat = t / BEAT
        dip = (1 - math.cos(TURN * beat)) / 2
        late = (math.cos(TURN * .12) - math.cos(TURN * (beat - .12))) / 2  # the head follows the knees
        sway = math.sin(TURN * beat / 2)
        pose = groove.copy()
        pose.root += Vector((.9 * sway, 0, -1.9 * dip))
        add(pose, SPINE1, 1.5 * dip, 1.5 * sway, 0)
        add(pose, CHEST, 2 * dip, 1.5 * sway, 0)
        add(pose, NECK, 3 * late, -1.5 * sway, 0)
        add(pose, HEAD, 7 * late, -4 * sway, 0)
        for s, sign in (("Left", 1), ("Right", -1)):
            add(pose, f"Character1_{s}Arm", 0, -5 * sign * dip, 0)
            add(pose, f"Character1_{s}Hand", 0, -8 * sign * late, 0)
        tap(pose, 20 * dip)
        replant(pose)
        shut = pulse(t, 2.0 * BEAT, .25, 2.3 * BEAT, .25)
        pose.face = {k: SMILE.get(k, 0) * (1 - shut) + BLISS.get(k, 0) * shut for k in SMILE | BLISS}
        pose.face["EYE_blkShape"] = pulse(t, .75 * BEAT, .1, .04, .14)
        return pose

    # Her feet in the dance: (beat, x, y, yaw, heel lift). Between two different places they step.
    steps = {
        "L": [(0, 0), (.1, 0), (.9, (13.5, 2, 16, 0)), (3.1, (13.5, 2, 16, 0)), (3.9, (4, 1.5, 10, 26)), (4.05, (4, 1.5, 10, 26)),
              (4.8, (10, 1.5, 12, 0)), (7.05, (10, 1.5, 12, 0)), (7.8, 0), (8, 0)],
        "R": [(0, 0), (1.1, 0), (1.9, (4, -.5, -6, 26)), (2.1, (4, -.5, -6, 26)), (2.9, (-6.5, -.5, -10, 0)),
              (7.05, (-6.5, -.5, -10, 0)), (7.8, 0), (8, 0)],
    }

    def foot_at(s, beat):
        def stand(where):
            if where == 0:
                return idle0.feet[s]
            x, y, yaw, heel = where
            turn = euler(z=yaw) @ euler(x=heel)
            sole = Vector((0, -3.2, -3.7))
            return Vector((x, y, 3.7)) + euler(z=yaw) @ sole - turn @ sole, euler(z=yaw) @ Vector((0, -1, 0)), turn
        for (b0, a), (b1, b) in zip(steps[s], steps[s][1:]):
            if beat <= b1:
                (p, k, f), (q, l, g) = stand(a), stand(b)
                if a == b:
                    return p, k, f
                share = smooth((beat - b0) / (b1 - b0))
                up = Vector((0, 0, 3.2 * math.sin(math.pi * share)))
                return p.lerp(q, share) + up, k.normalized().lerp(l.normalized(), share), f.slerp(g, share)

    def move(x, z, hips, chest, head, left, right, face):
        """A dance pose; feet are set later. left, right: wrist (from the chest), elbow direction, hand angles."""
        pose = groove.copy()
        pose.root = Vector((x, -4.5, z))
        for bone, angles in ((HIPS, hips), (SPINE, (0, -hips[1] * .5, 0)), (SPINE1, (0, -hips[1] * .4, 0)), (CHEST, chest),
                             (NECK, (0, head[1] * .3, head[2] * .3)), (HEAD, (head[0], head[1] * .7, head[2] * .7))):
            pose.bones[bone] = euler(*angles)
        place, turn = body.solve(pose)
        for s, (wrist, elbow, hand) in (("L", left), ("R", right)):
            body.reach(pose, s, body.point(place, turn, CHEST, wrist), turn[CHEST] @ Vector(elbow), euler(*hand))
        pose.face = dict(face)
        return pose

    up_l, up_r = ((25, -7, 31), (1, 0, -1), (0, -10, 0)), ((-24, 6, 31), (-1, 0, -1), (0, 10, 0))
    in_l, in_r = ((10, -13, 17), (1, 0, -.6), (0, 0, 0)), ((-10, -13, 17), (-1, 0, -.6), (0, 0, 0))
    out_l, out_r = ((27, -6, 18), (.6, .3, -1), (0, -25, 0)), ((-28, 6, 20), (-.6, .3, -1), (0, 25, 0))
    moves = [
        (0, groove),
        (1, move(7, 37.8, (3, -7, 10), (4, 4, -4), (4, 9, -4), up_l, in_r, BEAM)),
        (2, move(6, 39.3, (0, 4, 4), (0, -4, 0), (-3, -6, 0), out_l, in_r, BEAM)),
        (3, move(-2.5, 37.8, (3, 7, -4), (4, -4, 4), (4, -9, -10), in_l, up_r, BEAM)),
        (4, move(-1, 39.3, (0, -4, 0), (0, 4, 0), (-3, 6, -6), in_l, out_r, BEAM)),
        (5, move(1.5, 36.8, (6, 0, 0), (6, 0, 0), (8, 0, -8), in_l, in_r, JOY)),
        (5.5, move(1.5, 44, (0, 0, 0), (-5, 0, 0), (-8, 0, -8), up_l, up_r, JOY)),
        (6, move(1.5, 37, (4, 0, 0), (2, 0, 0), (4, 0, -8), out_l, out_r, JOY)),
        (6.5, move(4, 38, (0, -9, 6), (0, 5, 0), (0, 7, -8), out_l, out_r, BEAM)),
        (7, move(-1, 38, (0, 9, -2), (0, -5, 0), (0, -7, -8), out_l, out_r, BEAM)),
        (8, groove),
    ]

    def dance(t):
        beat = t / STEP
        pose = body.keys(moves, beat)
        for s in "LR":
            pose.feet[s] = foot_at(s, beat)
        hop = 6.5 * math.sin(math.pi * min(max((beat - 5.15) / .7, 0), 1))
        for s in "LR":
            p, k, f = pose.feet[s]
            pose.feet[s] = (p + Vector((0, 0, hop)), k, f @ euler(x=3.5 * hop))
        pose.root.z += 2.2 * math.sin(math.pi * min(max((beat - 7.05) / .75, 0), 1))  # a small hop back
        replant(pose)
        return pose

    # --- putting the headphones on: out from behind her hair, then the band swings up over her head ---

    def headphones(t):
        crouch = key(root=(0, -4.5, 38), phones=ON, extra={HEAD: (9, 0, -4), CHEST: (5, 0, 0)}, face=SMILE)
        proud = key(groove, extra={HEAD: (-3, 0, 0)}, face=BLISS)
        pose = body.keys([(0, idle0), (.4, crouch), (.85, crouch), (1.03, proud), (1.17, proud), (1.5, groove)], t)
        out = 1 - smooth((t - .25) / .47)  # 1: behind her hair, 0: at her ears
        path = (0, 17 * out, -14 * out + .5 * pulse(t, .75, .15, 0, .12), 100 * (1 - smooth((t - .35) / .55)),
                -10 + 15 * smooth((t - .14) / .38) - 5 * smooth((t - .86) / .16))
        pose.phones = path if t >= .25 else None
        share = smooth(t / .33) * (1 - smooth((t - 1.15) / .35))
        if share:
            place, turn = body.solve(pose)
            for s, sign in (("L", 1), ("R", -1)):
                S = "Character1_Left" if s == "L" else "Character1_Right"
                wrist, arm = place[S + "Hand"], place[S + "Arm"]
                spot = body.on_phones(place, turn, path, (sign * 20.5, -1, 0)) + turn[HEAD] @ Vector((sign * 1, -1, -8))
                elbow = place[S + "ForeArm"] - (arm + wrist) / 2
                elbow = elbow.normalized().lerp(turn[CHEST] @ Vector((sign, -.1, -.5)), share)
                hand = NONE.slerp(euler(0, -20 * sign, 0), share)
                body.reach(pose, s, wrist.lerp(spot, share), elbow, pose.bones[S + "Hand"].slerp(hand, share))
        return pose

    clips = {
        "idle": Clip(24, 12, True, idle_at, hair=False),
        "blink": Clip(24, 12, False, blink, hair=False),
        "look": Clip(48, 12, False, finish(look), settle=6),
        "walk": Clip(18, 15, True, walk, hair=False, stride=True),
        "sit": Clip(36, 12, True, finish(sit)),
        "sulk": Clip(72, 10, True, finish(sulking), rests=((0, 28), (32, 35), (43, 49), (62, 66)), petting=32),
        "sleep": Clip(40, 10, True, finish(sleep)),
        "wake": Clip(36, 12, False, finish(wake), settle=8),
        "wave": Clip(30, 12, False, finish(wave), settle=6),
        "happy": Clip(20, 12, False, finish(happy), settle=5),
        "annoyed": Clip(32, 12, False, finish(annoyed), settle=6),
        "held": Clip(24, 12, True, finish(held), grip=lambda: Vector((0, 0, 110))),
        "fall": Clip(12, 12, True, finish(fall)),
        "land": Clip(14, 12, False, land, hair=False),
        "headphones": Clip(18, 12, False, finish(headphones), settle=6),
        "listen": Clip(48, 12, True, finish(listen)),
        "dance": Clip(56, 15, True, finish(dance), start=5, settle=6),
        "sitdown": Clip(13, 12, False, finish(sitdown), settle=5),
        "sitblink": Clip(36, 12, False, finish(sitblink), start=4, settle=6),
        "sitlook": Clip(36, 12, False, finish(sitlook), start=4, settle=6),
        "sitsway": Clip(72, 12, False, finish(sitsway), start=4, settle=6),
        "stretch": Clip(35, 12, False, finish(stretching), settle=6),
        "yawn": Clip(35, 12, False, finish(yawning), settle=6),
        "preen": Clip(35, 12, False, finish(preen), settle=6),
        "pat": Clip(28, 12, False, finish(pat), settle=6, hold=(6, 21)),
        "sitpat": Clip(28, 12, False, finish(sitpat), start=4, settle=6, hold=(6, 21)),
        "think": Clip(36, 12, False, finish(think), settle=5, hold=(6, 30)),
        "sitthink": Clip(36, 12, False, finish(sitthink), start=4, settle=5, hold=(6, 30)),
        "dizzy": Clip(42, 12, False, finish(dizzy), settle=6),
    }
    for name in ("headphones", "dance"):  # their hair joins up with listen's first picture
        clips[name].joins = clips["listen"]
    for name in ("sitdown", "sitblink", "sitlook", "sitsway", "sitpat", "sitthink"):
        clips[name].joins = clips["sit"]
    return clips
