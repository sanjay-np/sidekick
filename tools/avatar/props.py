"""Small things she holds: our own models, in cm, made of boxes and turned shapes.

Each function gives points, faces and the material of each face. x is to her left, y to her back, z up: what is at
negative y is what the viewer sees of a thing she holds in front of her."""
import math

from mathutils import Matrix, Vector


class Shape:
    def __init__(self):
        self.points, self.faces, self.kinds, self.smooth = [], [], [], []

    def box(self, centre, size, kind, turn=None):
        """turn: a rotation about the origin, after the box is in its place."""
        start = len(self.points)
        for x in (-.5, .5):
            for y in (-.5, .5):
                for z in (-.5, .5):
                    p = Vector(centre) + Vector((x * size[0], y * size[1], z * size[2]))
                    self.points.append(turn @ p if turn else p)
        for face in ((0, 1, 3, 2), (4, 6, 7, 5), (0, 4, 5, 1), (2, 3, 7, 6), (0, 2, 6, 4), (1, 5, 7, 3)):
            self.add([start + i for i in face], kind, False)

    def add(self, face, kind, smooth):
        self.faces.append(face)
        self.kinds.append(kind)
        self.smooth.append(smooth)

    def ring(self, rows, kind):
        """A surface through closed rings of points; seen from outside the points of a ring run to the left."""
        start, n = len(self.points), len(rows[0])
        self.points += [p for row in rows for p in row]
        for i in range(len(rows) - 1):
            for k in range(n):
                a, b = start + i * n, start + (i + 1) * n
                self.add([a + k, a + (k + 1) % n, b + (k + 1) % n, b + k], kind, True)

    def lathe(self, profile, kind, count=24):
        """profile: (radius, z), going up on the outside and down on the inside."""
        self.ring([[Vector((r * math.cos(2 * math.pi * k / count), r * math.sin(2 * math.pi * k / count), z))
                    for k in range(count)] for r, z in profile], kind)


def turned(axis, degrees):
    return Matrix.Rotation(math.radians(degrees), 3, axis)


def book():
    """Open, its back to the viewer; the middle of the spine is the origin."""
    shape = Shape()
    for side in (1, -1):
        turn = turned("Z", 24 * side)
        shape.box((side * 6.1, 0, 0), (12, .7, 15), "red", turn)
        shape.box((side * 5.7, .95, 0), (11, 1.2, 13.8), "white", turn)
    shape.box((0, -.1, 0), (1.3, .9, 15.1), "brown")
    shape.box((-6.4, -.45, 2), (6, .3, 4.5), "white", turned("Z", -24))
    return shape


def cup():
    """The origin is in the middle of it."""
    shape = Shape()
    shape.lathe([(.01, -3.2), (2.7, -3.2), (3.1, -2.6), (3.25, -1.2)], "white")
    shape.lathe([(3.27, -1.2), (3.32, .6)], "orange")
    shape.lathe([(3.3, .6), (3.4, 3.1), (3.1, 3.3), (2.9, 3.0), (2.8, 2.2)], "white")
    shape.lathe([(2.85, 2.2), (.01, 2.2)], "brown")
    rows = []
    for i in range(13):  # the handle, on the side the viewer sees
        a = math.radians(-100 + 200 * i / 12)
        out = Vector((math.cos(a), 0, math.sin(a)))
        middle = Vector((3.0, 0, 0)) + out * 1.9
        rows.append([middle + out * (.5 * math.cos(2 * math.pi * k / 10)) + Vector((0, .5 * math.sin(2 * math.pi * k / 10), 0))
                     for k in range(10)])
    shape.ring(rows, "white")
    return shape


def laptop():
    """Open; the origin is the middle of the hinge, and the keys are towards her."""
    shape = Shape()
    shape.box((0, 5.6, 0), (17, 11, .9), "white")
    shape.box((0, 4.6, .5), (14.5, 5.5, .3), "brown")
    lid = turned("X", 14)
    shape.box((0, 0, 5.9), (17, .8, 11.4), "white", lid)
    shape.box((0, .45, 6.0), (15.4, .2, 9.6), "teal", lid)
    shape.box((0, -.5, 6.2), (3, .3, 3), "orange", lid @ turned("Y", 0))
    return shape


PROPS = {"book": book, "cup": cup, "laptop": laptop}
