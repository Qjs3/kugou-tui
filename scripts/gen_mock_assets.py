#!/usr/bin/env python3
"""Generate the built-in mock library: synthesized audio, cover art and LRC files.

All assets are generated from scratch (no third-party music or artwork), so the
mock library is safe to ship. Requires python3 + PIL and ffmpeg (libvorbis).

Usage: python3 scripts/gen_mock_assets.py
"""
from __future__ import annotations

import json
import math
import os
import random
import struct
import subprocess
import tempfile
import wave
from pathlib import Path

from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets" / "mock"
AUDIO = ASSETS / "audio"
COVERS = ASSETS / "covers"
LYRICS = ASSETS / "lyrics"

ARTISTS = [
    {"id": "ar1", "name": "林深", "bio": "独立唱作人，擅长把夜色写进旋律里。", "avatar": "covers/ar1.png"},
    {"id": "ar2", "name": "雾屿乐队", "bio": "来自海边的四人乐队，声音里有潮湿的风。", "avatar": "covers/ar2.png"},
    {"id": "ar3", "name": "苏晚", "bio": "治愈系女声，用温柔记录日常。", "avatar": "covers/ar3.png"},
    {"id": "ar4", "name": "星河计划", "bio": "电子音乐双人组，专注合成器与太空感。", "avatar": "covers/ar4.png"},
    {"id": "ar5", "name": "阿澈", "bio": "街头说唱新人，押韵是他的日记本。", "avatar": "covers/ar5.png"},
    {"id": "ar6", "name": "南风", "bio": "民谣歌者，背着吉他走过南方十二城。", "avatar": "covers/ar6.png"},
]

ALBUMS = [
    {"id": "al1", "name": "夜航船", "artist_ids": ["ar1"], "cover": "covers/c01.png",
     "release_date": "2025-11-02", "description": "写给深夜未眠人的八首歌。", "song_ids": ["s01", "s07"]},
    {"id": "al2", "name": "潮汐之间", "artist_ids": ["ar2"], "cover": "covers/c02.png",
     "release_date": "2025-08-19", "description": "潮起潮落之间，是我们没说出口的话。", "song_ids": ["s02", "s10"]},
    {"id": "al3", "name": "晚风来信", "artist_ids": ["ar3"], "cover": "covers/c03.png",
     "release_date": "2026-01-12", "description": "把傍晚的风折成一封信寄给你。", "song_ids": ["s03", "s09"]},
    {"id": "al4", "name": "星际漫游", "artist_ids": ["ar4"], "cover": "covers/c04.png",
     "release_date": "2025-06-06", "description": "一次没有返程票的合成器旅行。", "song_ids": ["s04", "s08"]},
    {"id": "al5", "name": "街角笔记", "artist_ids": ["ar5"], "cover": "covers/c05.png",
     "release_date": "2025-09-30", "description": "街角、便利店与凌晨三点的押韵。", "song_ids": ["s05", "s11"]},
    {"id": "al6", "name": "南方以南", "artist_ids": ["ar6"], "cover": "covers/c06.png",
     "release_date": "2024-12-20", "description": "南方以南，有海风和旧车站。", "song_ids": ["s06", "s12"]},
]

COLORS = [
    ("#1e3a8a", "#7c3aed"), ("#0f766e", "#0ea5e9"), ("#9d174d", "#fb7185"),
    ("#312e81", "#06b6d4"), ("#7c2d12", "#f59e0b"), ("#14532d", "#84cc16"),
    ("#334155", "#64748b"), ("#4c1d95", "#ec4899"), ("#831843", "#f97316"),
    ("#1e40af", "#38bdf8"), ("#3f3f46", "#a1a1aa"), ("#065f46", "#34d399"),
]

# (id, title, artist, album, seconds, tags, playable, kind, bpm, root)
SONGS = [
    ("s01", "夜航船", "ar1", "al1", 36, ["流行", "民谣"], True, "normal", 92, 196),
    ("s02", "潮汐之间", "ar2", "al2", 38, ["独立", "摇滚"], True, "word", 108, 174),
    ("s03", "晚风来信", "ar3", "al3", 36, ["流行", "治愈"], True, "instrumental", 84, 220),
    ("s04", "星际漫游", "ar4", "al4", 40, ["电子", "氛围"], True, "none", 118, 130),
    ("s05", "街角笔记", "ar5", "al5", 36, ["说唱"], False, "normal", 96, 164),
    ("s06", "南方以南", "ar6", "al6", 36, ["民谣"], True, "normal", 88, 185),
    ("s07", "雨停之前", "ar1", "al1", 34, ["民谣", "治愈"], True, "normal_trans", 80, 207),
    ("s08", "霓虹回声", "ar4", "al4", 38, ["电子", "合成器"], True, "normal", 124, 146),
    ("s09", "凌晨三点", "ar3", "al3", 36, ["流行", "夜晚"], True, "normal", 90, 233),
    ("s10", "逆风信号", "ar2", "al2", 36, ["摇滚", "独立"], True, "word", 112, 155),
    ("s11", "坏掉的唱片", "ar5", "al5", 32, ["说唱"], True, "broken", 100, 175),
    ("s12", "开往南方以南的绿皮火车经过很多站台", "ar6", "al6", 44, ["民谣", "叙事"], True, "long", 76, 196),
]

# Lyrics: list of (start_seconds, original, translation|None)
LYRICS_TEXT = {
    "s01": [
        (1.0, "夜色把港口轻轻盖上", "Night gently covers the harbor"),
        (5.0, "我解开缆绳 没有方向", "I cast off the ropes, with no direction"),
        (9.0, "远处的灯塔忽明忽暗", "The lighthouse flickers in the distance"),
        (13.0, "像谁在替我把前路照亮", "As if someone lights the way for me"),
        (17.0, "让风带我走 越过沉默的海", "Let the wind carry me across the silent sea"),
        (21.0, "所有的告别 都留在身后", "All farewells are left behind"),
        (25.0, "如果明天醒来 还没有靠岸", "If I wake tomorrow and still haven't reached shore"),
        (29.0, "就让我继续 做一个夜航的人", "Let me keep sailing through the night"),
        (33.0, "夜航船 不靠岸", "Night boat, never docks"),
    ],
    "s02": [
        (1.0, "潮水漫过礁石的时候", None),
        (5.0, "我们站在风的尽头", None),
        (9.0, "浪花写下又擦去名字", None),
        (13.0, "像青春从不肯停留", None),
        (17.0, "听见了吗 海在对岸呼喊", None),
        (21.0, "那些没说完的话 都交给潮汐", None),
        (25.0, "涨落之间 我们终于明白", None),
        (29.0, "离开也是一种回来", None),
        (33.0, "潮汐之间 再见一面", None),
    ],
    "s04": [
        (1.0, "（纯音乐）", None),
    ],
    "s05": [
        (1.0, "街角便利店的灯还亮着", None),
        (5.0, "收银台前放着没写完的歌", None),
        (9.0, "我数着硬币 也数着选择", None),
        (13.0, "把今天折好 放进口袋了", None),
        (17.0, "街角笔记 写满没关系", None),
        (21.0, "每一步都算数 每一笔都清醒", None),
        (25.0, "就算没人听 我也要唱到底", None),
        (29.0, "这是我和这座城市之间的秘密", None),
        (33.0, "街角笔记 未完待续", None),
    ],
    "s06": [
        (1.0, "绿皮火车摇啊摇", None),
        (5.0, "摇过稻田和石桥", None),
        (9.0, "阿婆站在村口招手", None),
        (13.0, "说南方以南花期正好", None),
        (17.0, "我带了一把旧吉他", None),
        (21.0, "和没寄出的明信片", None),
        (25.0, "风从海面吹过来", None),
        (29.0, "把乡愁吹得好远", None),
        (33.0, "南方以南 有我另一个家", None),
    ],
    "s07": [
        (1.0, "乌云在屋檐上坐了很久", "Dark clouds sat on the eaves for a long time"),
        (5.0, "雨滴数着窗台的灰尘", "Raindrops count the dust on the windowsill"),
        (9.0, "你说等雨停了就出发", "You said we'd leave when the rain stops"),
        (13.0, "可伞一直收在门后", "But the umbrella stayed behind the door"),
        (17.0, "雨停之前 再聊一会儿", "Talk with me a little longer before the rain stops"),
        (21.0, "把没说完的话都讲完", "Finish all the words left unsaid"),
        (25.0, "等天晴了 路会很长", "When the sky clears, the road will be long"),
        (29.0, "而我会记得这个午后", "And I will remember this afternoon"),
        (32.0, "雨停之前", "Before the rain stops"),
    ],
    "s08": [
        (1.0, "霓虹在雨后苏醒", None),
        (5.0, "街道是流动的像素", None),
        (9.0, "我把耳机音量调大", None),
        (13.0, "城市变成一段合成器", None),
        (17.0, "回声穿过高楼和隧道", None),
        (21.0, "你从光的背面走来", None),
        (25.0, "我们踩着同一个节拍", None),
        (29.0, "在午夜的电波里相遇", None),
        (33.0, "霓虹回声 循环播放", None),
    ],
    "s09": [
        (1.0, "凌晨三点 城市终于安静", None),
        (5.0, "手机屏幕亮着你的消息", None),
        (9.0, "我打了很多字又删去", None),
        (13.0, "最后只回了一个表情", None),
        (17.0, "是不是所有大人都这样", None),
        (21.0, "把心事藏进未发送的草稿箱", None),
        (25.0, "如果此刻你也还没睡", None),
        (29.0, "就听我唱完这一首", None),
        (33.0, "凌晨三点 晚安", None),
    ],
    "s10": [
        (1.0, "风从北面吹来的时候", None),
        (5.0, "我把外套拉链拉到顶", None),
        (9.0, "他们说我走错了方向", None),
        (13.0, "我偏要迎着风往前闯", None),
        (17.0, "逆风信号 在胸口闪", None),
        (21.0, "心跳是最准的节拍器", None),
        (25.0, "就算声音被吹散", None),
        (29.0, "也要让这山谷听见", None),
        (33.0, "逆风信号 永不掉线", None),
    ],
    "s12": [
        (1.0, "开往南方以南的绿皮火车经过很多站台，我在第三个站台买了一杯热豆浆，看窗外的人们匆匆忙忙地上车又下车，突然觉得离别其实没有什么可怕", None),
        (6.0, "列车员推着小车经过，说小伙子你的票根掉了", None),
        (11.0, "我把票根夹进那本很久没有翻开的笔记本里，里面还躺着去年没寄出的明信片，邮戳模糊得看不清日期", None),
        (17.0, "穿过隧道的时候车窗变成一面镜子，照出我这些年的样子：好像没怎么变，又好像什么都变了，只有吉他还在身边", None),
        (23.0, "那些在站台上挥手的人啊，请你们一定要过得好", None),
        (29.0, "如果有一天你也坐上这趟车，记得替我看一眼南方的海，看它是不是和歌里唱的一样蓝，一样辽阔，一样安静", None),
        (36.0, "开往南方以南的绿皮火车，还在继续往前开", None),
    ],
}

PLAYLISTS = [
    {"id": "pl1", "name": "深夜电台", "description": "夜深了，把耳机戴上，让这些歌陪你到天亮。",
     "tags": ["夜晚", "治愈", "民谣"], "cover": "#6d28d9", "emoji": "🌙", "pinned": True,
     "song_ids": ["s01", "s07", "s09", "s06", "s03"]},
    {"id": "pl2", "name": "专注工作", "description": "少一点人声，多一点心流。",
     "tags": ["专注", "器乐", "电子"], "cover": "#0f766e", "emoji": "🎯", "pinned": False,
     "song_ids": ["s04", "s08", "s03"]},
    {"id": "pl3", "name": "华语新声", "description": "本周值得一听的华语原创。",
     "tags": ["华语", "新歌", "推荐"], "cover": "#be123c", "emoji": "🎤", "pinned": False,
     "song_ids": ["s01", "s02", "s06", "s10"]},
    {"id": "pl4", "name": "City Pop 漫游", "description": "霓虹、合成器与夜晚的城市。",
     "tags": ["CityPop", "复古", "夜晚"], "cover": "#0369a1", "emoji": "🌆", "pinned": False,
     "song_ids": ["s08", "s09", "s04"]},
    {"id": "pl5", "name": "运动节拍", "description": "跟着鼓点跑起来。",
     "tags": ["运动", "燃", "节奏"], "cover": "#c2410c", "emoji": "🏃", "pinned": False,
     "song_ids": ["s10", "s02", "s08", "s05"]},
]

CHARTS = [
    {"id": "ch1", "name": "飙升榜", "description": "24 小时热度上升最快", "song_ids": ["s08", "s01", "s02", "s09", "s10"]},
    {"id": "ch2", "name": "新歌榜", "description": "新鲜出炉的原创作品", "song_ids": ["s07", "s08", "s03", "s06", "s12"]},
    {"id": "ch3", "name": "热歌榜", "description": "大家都在听", "song_ids": ["s01", "s09", "s02", "s06", "s04"]},
]

HOT_SEARCHES = ["夜航船", "林深", "潮汐", "晚风", "纯音乐", "南方以南", "霓虹"]


def fmt_ts(sec: float) -> str:
    m = int(sec // 60)
    s = sec - m * 60
    return f"[{m:02d}:{s:05.2f}]"


def write_lrc(path: Path, title: str, artist: str, album: str, rows, word_rows=None):
    lines = [f"[ti:{title}]", f"[ar:{artist}]", f"[al:{album}]", "[by:kgm mock]", "[offset:0]"]
    if word_rows:
        for start, text, _ in word_rows:
            # Give every character a timestamp spread across 70% of a 4s slot.
            chars = [c for c in text]
            step = 2.6 / max(1, len(chars))
            out = []
            for i, c in enumerate(chars):
                t = start + i * step
                out.append(f"<{fmt_ts(t)[1:-1]}>{c}")
            lines.append(fmt_ts(start) + "".join(out))
    else:
        for start, text, _ in rows:
            lines.append(fmt_ts(start) + text)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def write_translation(path: Path, rows):
    lines = []
    for start, _text, trans in rows:
        if trans:
            lines.append(fmt_ts(start) + trans)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")


def synth(path: Path, seconds: int, bpm: int, root: int, seed: int):
    sr = 22050
    n = seconds * sr
    rng = random.Random(seed)
    beat = 60.0 / bpm
    # pentatonic-ish scale offsets
    scale = [0, 2, 4, 7, 9, 12, 14, 16]
    prog = [0, -3, -5, -7] if seed % 2 == 0 else [0, 4, -3, 2]
    melody = [rng.choice(scale) for _ in range(seconds * 2)]
    buf = [0.0] * n
    for i in range(n):
        t = i / sr
        bar = int(t / (beat * 4))
        chord = root * (2 ** (prog[bar % len(prog)] / 12.0))
        # soft pad chord
        pad = 0.07 * (math.sin(2 * math.pi * chord * t) + 0.6 * math.sin(2 * math.pi * chord * 1.5 * t) + 0.4 * math.sin(2 * math.pi * chord * 2 * t))
        pad *= 0.6 + 0.4 * math.sin(2 * math.pi * (t / (beat * 4)))
        # bass pluck every beat
        bt = t % beat
        bass_f = chord / 2
        bass = 0.22 * math.sin(2 * math.pi * bass_f * t) * math.exp(-bt * 5.0)
        # melody pluck every half beat
        hb = beat / 2
        ht = t % hb
        idx = int(t / hb)
        mf = root * (2 ** ((melody[idx % len(melody)] + 12) / 12.0))
        env = math.exp(-ht * 7.0)
        melody_s = 0.2 * (math.sin(2 * math.pi * mf * t) + 0.25 * math.sin(4 * math.pi * mf * t)) * env
        # kick and hat
        bt2 = t % beat
        kick = 0.28 * math.sin(2 * math.pi * (55 + 70 * math.exp(-bt2 * 28)) * t) * math.exp(-bt2 * 18)
        hat = (rng.random() * 2 - 1) * 0.035 * math.exp(-((t % hb) * 40))
        fade = min(1.0, t / 1.2) * min(1.0, (seconds - t) / 1.5)
        buf[i] = max(-1.0, min(1.0, (pad + bass + melody_s + kick + hat) * fade))
    with tempfile.NamedTemporaryFile(suffix=".wav", delete=False) as tf:
        wav_path = tf.name
    try:
        with wave.open(wav_path, "wb") as w:
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(sr)
            frames = bytearray()
            for v in buf:
                frames += struct.pack("<h", int(v * 30000))
            w.writeframes(frames)
        subprocess.run(
            ["ffmpeg", "-y", "-loglevel", "error", "-i", wav_path,
             "-c:a", "libvorbis", "-q:a", "3", str(path)],
            check=True,
        )
    finally:
        os.unlink(wav_path)


def make_cover(path: Path, c1: str, c2: str, label: str, seed: int, size=512):
    rng = random.Random(seed)
    img = Image.new("RGB", (size, size))
    px = img.load()
    a = tuple(int(c1[i:i + 2], 16) for i in (1, 3, 5))
    b = tuple(int(c2[i:i + 2], 16) for i in (1, 3, 5))
    for y in range(size):
        for x in range(size):
            t = (x + y) / (2 * size)
            px[x, y] = tuple(int(a[k] * (1 - t) + b[k] * t) for k in range(3))
    overlay = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(overlay)
    for _ in range(7):
        r = rng.randint(40, 170)
        cx, cy = rng.randint(0, size), rng.randint(0, size)
        col = (255, 255, 255, rng.randint(14, 46)) if rng.random() < 0.6 else (0, 0, 0, rng.randint(14, 36))
        d.ellipse([cx - r, cy - r, cx + r, cy + r], fill=col)
    overlay = overlay.filter(ImageFilter.GaussianBlur(6))
    img = Image.alpha_composite(img.convert("RGBA"), overlay)
    d = ImageDraw.Draw(img)
    # geometric accents
    for k in range(3):
        x0 = rng.randint(40, size - 180)
        y0 = rng.randint(40, size - 180)
        d.rounded_rectangle([x0, y0, x0 + rng.randint(70, 160), y0 + rng.randint(70, 160)],
                            radius=26, outline=(255, 255, 255, 70), width=3)
    # big label
    try:
        from PIL import ImageFont
        font = None
        for cand in ["/usr/share/fonts/TTF/DejaVuSans-Bold.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]:
            if os.path.exists(cand):
                font = ImageFont.truetype(cand, 132)
                break
        if font:
            bbox = d.textbbox((0, 0), label, font=font)
            w, h = bbox[2] - bbox[0], bbox[3] - bbox[1]
            d.text(((size - w) / 2, (size - h) / 2 - 10), label, font=font, fill=(255, 255, 255, 235))
        else:
            d.text((size // 2 - 40, size // 2 - 30), label, fill=(255, 255, 255, 235))
    except Exception:
        d.text((size // 2 - 40, size // 2 - 30), label, fill=(255, 255, 255, 235))
    img.convert("RGB").save(path, "PNG", optimize=True)


def main():
    for d in (AUDIO, COVERS, LYRICS):
        d.mkdir(parents=True, exist_ok=True)
    artist_names = {a["id"]: a["name"] for a in ARTISTS}
    album_names = {a["id"]: a["name"] for a in ALBUMS}
    songs_json = []
    for idx, (sid, title, ar, al, secs, tags, playable, kind, bpm, root) in enumerate(SONGS):
        audio = f"audio/{sid}.ogg"
        cover = f"covers/{sid}.png"
        synth(ROOT / "assets" / "mock" / audio, secs, bpm, root, seed=idx + 1)
        make_cover(ROOT / "assets" / "mock" / cover, *COLORS[idx % len(COLORS)], f"{idx + 1:02d}", seed=idx + 1)
        lyric = None
        translation = None
        instrumental = False
        if kind not in ("none", "instrumental", "broken"):
            rows = LYRICS_TEXT[sid]
            word_rows = rows if kind == "word" else None
            lyric = f"lyrics/{sid}.lrc"
            write_lrc(ROOT / "assets" / "mock" / lyric, title, artist_names[ar], album_names[al], rows, word_rows)
            if any(t for _, _, t in rows):
                translation = f"lyrics/{sid}.trans.lrc"
                write_translation(ROOT / "assets" / "mock" / translation, rows)
        elif kind == "instrumental":
            instrumental = True
        elif kind == "broken":
            lyric = f"lyrics/{sid}.lrc"
            (ROOT / "assets" / "mock" / lyric).write_text("这不是一段合法的 LRC\n没有任何时间戳\n", encoding="utf-8")
        songs_json.append({
            "id": sid, "title": title, "artist_ids": [ar], "album_id": al,
            "duration_ms": secs * 1000, "cover": cover, "source": "mock",
            "qualities": ["standard", "high", "lossless"],
            "playable": playable,
            "restricted_reason": None if playable else "会员专享，暂无版权（Mock 演示不可播）",
            "tags": tags, "track_no": idx + 1, "audio": audio,
            "lyric": lyric, "translation": translation, "instrumental": instrumental,
        })
    # artist + album covers (reuse palettes)
    for i, ar in enumerate(ARTISTS):
        make_cover(ROOT / "assets" / "mock" / "covers" / f"{ar['id']}.png", *COLORS[(i + 3) % len(COLORS)], f"A{i + 1}", seed=100 + i)
    library = {
        "hot_searches": HOT_SEARCHES,
        "artists": ARTISTS,
        "albums": ALBUMS,
        "songs": songs_json,
        "playlists": PLAYLISTS,
        "charts": CHARTS,
    }
    (ASSETS / "library.json").write_text(json.dumps(library, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"generated {len(songs_json)} songs, {len(PLAYLISTS)} playlists -> {ASSETS}")


if __name__ == "__main__":
    main()
