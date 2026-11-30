"""Draw Catapult's original launcher mark at the sizes used by Windows and egui."""
from pathlib import Path

from PIL import Image, ImageDraw


def draw_icon():
    # A throwing arm, triangular carriage, two wheels and a stone in flight.
    image = Image.new("RGBA", (512, 512))
    draw = ImageDraw.Draw(image)
    draw.rounded_rectangle((8, 8, 504, 504), 98, fill="#741d29")
    draw.rounded_rectangle((23, 23, 489, 489), 86, fill="#a32e37")
    ivory, shadow = "#fff1d5", "#59202b"
    draw.ellipse((332, 69, 398, 135), fill=ivory)
    draw.line([(154, 333), (227, 209), (306, 333)], fill=shadow, width=42)
    draw.line([(154, 319), (227, 194), (306, 319)], fill=ivory, width=32)
    draw.line([(131, 111), (327, 278)], fill=shadow, width=44)
    draw.line([(134, 103), (325, 265)], fill=ivory, width=32)
    draw.polygon([(101, 114), (134, 72), (162, 96), (132, 137)], fill=ivory)
    draw.ellipse((208, 173, 249, 214), fill=shadow)
    draw.rounded_rectangle((95, 306, 403, 348), 15, fill=ivory)
    for x in (146, 352):
        draw.ellipse((x - 38, 336, x + 38, 412), fill=shadow)
        draw.ellipse((x - 29, 345, x + 29, 403), fill=ivory)
        draw.ellipse((x - 10, 364, x + 10, 384), fill=shadow)
    return image


if __name__ == "__main__":
    assets = Path(__file__).resolve().parents[1] / "crates/launcher-app/assets"
    icon = draw_icon()
    icon.resize((256, 256), Image.Resampling.LANCZOS).save(assets / "catapult.png")
    icon.save(assets / "catapult.ico", sizes=[(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)])
