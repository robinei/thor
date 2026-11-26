#!/usr/bin/env python3
"""An app at a UI scale in ClamShell nested in headless sway: configured in its own size, told the scale,
drawn for it and shown one to one, and the pointer given in its own coordinates.

The app is crates/compositor/examples/fractional-client.rs, which draws a 1-pixel checker of red and green
at the scale it is told: any resampling between its buffer and the screen shows as mixed colours. With
the UI scale at 1.5 for All, on the nested top screen of 960x540 it is configured to 640x360 and draws
960x540, which fills the screen pixel for pixel; the pointer at the screen's middle is at its (320, 180).
The UI scale's tile stepped to 1.75 reaches it at once: configured to 548x308, it draws 959x539, which is
shown one to one too. Moved to the second screen, it is configured to that screen's area over 1.75,
which isn't whole there: its buffer, rounded to whole pixels, is shown one to one all the same.

Build first (in clamshell/): cargo build
    cargo build -p clamshell-compositor --examples
Needs sway, grim and dbus-daemon. Screenshots and logs stay in a temporary directory, printed and kept when
the run fails.
"""
import re
import subprocess

from nested_env import BIN, Nested

RED = (0xc0, 0x30, 0x30)
GREEN = (0x30, 0xc0, 0x30)


def near(pixel, colour):
    return all(abs(a - b) <= 3 for a, b in zip(pixel, colour))


def checker_misses(n, width, height, left=0):
    """How many pixels of an area of `width` by `height` aren't the checker's, as the app draws it from
    the area's corner: red where x + y is even, green where odd. The area is at the top screen's corner,
    or with `left`, the first red pixel at or right of x `left`, in rows from the top."""
    image_width, image_height, data = n.image()
    pixel = lambda x, y: data[(y * image_width + x) * 3:(y * image_width + x) * 3 + 3]
    corner = (0, 0) if left == 0 else next(((x, y) for y in range(image_height) for x in range(left, image_width) if near(pixel(x, y), RED)), None)
    if corner is None:
        return width * height
    misses = 0
    for y in range(height):
        for x in range(width):
            at = (corner[0] + x, corner[1] + y)
            if at[0] >= image_width or at[1] >= image_height or not near(pixel(*at), RED if (x + y) % 2 == 0 else GREEN):
                misses += 1
    return misses


def main():
    fixture = Nested(prefix="clamshell-ui-scale-")
    settings = fixture.directory / "data/clamshell/settings"
    settings.mkdir(parents=True)
    (settings / "all.json").write_text('{"settings":{"uiscale":150}}\n')
    with fixture as n:
        client = n.spawn([str(BIN.parent / "examples/fractional-client")], "app", n.nested)
        log = n.directory / "app.log"

        def drawn():
            """The app's drawings so far: (width, height, scale in 120ths, buffer width, buffer height)."""
            return [tuple(map(int, m)) for m in re.findall(r"drawn (\d+) (\d+) scale (\d+) buffer (\d+) (\d+)", log.read_text())]

        n.wait(lambda: (640, 360, 180, 960, 540) in drawn(), "the app drawn at 1.5 in 640x360")
        assert "buffer-scale 2" in log.read_text(), "the whole scale above 1.5 told too"
        n.wait(lambda: checker_misses(n, 960, 540) == 0, "its 960x540 checker on the top screen, pixel for pixel")
        n.shot("at-1.5")

        pointer = n.spawn([str(BIN.parent / "examples/pointer")], "pointer", n.host, stdin=subprocess.PIPE)
        def pointed():
            # Moved off and back each time, as the virtual pointer may not be there for the first move.
            pointer.stdin.write(b"470 260\n480 270\n")
            pointer.stdin.flush()
            return re.search(r"pointer 320(\.0+)? 180(\.0+)?\b", log.read_text())
        n.wait(pointed, "the pointer at the screen's middle at the app's")

        n.control("tab", "settings")
        n.control("tap", "setting", "uiscale")
        n.wait(lambda: (548, 308, 210, 959, 539) in drawn(), "the app drawn again at 1.75 in 548x308")
        n.wait(lambda: checker_misses(n, 959, 539) == 0, "its 959x539 checker on the top screen, pixel for pixel")
        n.shot("at-1.75")

        n.control("window", "down")
        n.wait(lambda: drawn()[-1][2] == 210 and drawn()[-1][0] <= 620 * 120 // 210, "the app configured to the second screen's area over 1.75")
        # There 1.75 doesn't divide the area: a buffer rounded to whole pixels is still shown one to one.
        width, height, _, buffer_width, buffer_height = drawn()[-1]
        assert (buffer_width, buffer_height) != (width * 7 / 4, height * 7 / 4), f"{width}x{height} at 1.75 is whole: no rounding to check"
        n.wait(lambda: checker_misses(n, buffer_width, buffer_height, left=960) == 0, f"its {buffer_width}x{buffer_height} checker below, pixel for pixel")
        n.shot("below")
        assert client.poll() is None, "the app still runs"
        pointer.stdin.close()
    print("ui scale: ok")


if __name__ == "__main__":
    main()
