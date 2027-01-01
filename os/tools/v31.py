"""Конвертер видео OS31 V31. Нужны FFmpeg с ffprobe и Python с NumPy."""
import argparse
from collections import deque
import json
import os
import shutil
import struct
import subprocess
import tempfile
from contextlib import ExitStack, contextmanager
from pathlib import Path

import numpy as np

FPS = 24
DELAY = 1105
MP3 = 384  # 1152 отсчёта стерео MP3 при 48 кГц, 128 кбит/с
HEADER = struct.Struct("<4sHHHHIIH2sQ")
PACKET = struct.Struct("<4sIIHH")


def blocks(frames):
    return (frames * 2000 + DELAY + 1151) // 1152 if frames else 0


@contextmanager
def pipe(command):
    with subprocess.Popen(command, stdout=subprocess.PIPE, stdin=subprocess.DEVNULL) as process:
        try:
            yield process
        finally:
            if process.poll() is None:
                process.terminate()


def packed(rgb):
    return ((rgb[..., 0] << 11) | (rgb[..., 1] << 5) | rgb[..., 2]).astype("<u2")


def distance(a, b):
    # Компоненты уже в шкале 5:6:5. В зелёном один шаг вдвое меньше.
    d = (a - b) ** 2
    return 64 * (d[..., 0] + d[..., 2]) + 16 * d[..., 1]


def palette(points, count):
    """По одной локальной палитре на квадрат. Сначала берём наиболее удалённые цвета."""
    row = np.arange(len(points))
    error = distance(points, points.mean(axis=1, keepdims=True))
    colors = np.empty((len(points), count, 3), dtype=np.int32)
    for i in range(count):
        colors[:, i] = points[row, error.argmax(axis=1)]
        d = distance(points, colors[:, i:i+1])
        error = d if i == 0 else np.minimum(error, d)
    for _ in range(2):
        indices = distance(points[:, :, None], colors[:, None]).argmin(axis=2)
        mask = (indices[:, None] == np.arange(count)[None, :, None]).astype(np.int32)
        totals = mask @ points
        sizes = mask.sum(axis=2, keepdims=True, dtype=np.int32)
        colors = (totals + sizes // 2) // np.maximum(sizes, 1)
    restored = colors[row[:, None], indices]
    bits = 1 if count == 2 else 2
    maps = (indices << (np.arange(16) * bits)).sum(axis=1).astype("<u2" if bits == 1 else "<u4")
    return restored, packed(colors), maps.view("u1").reshape(len(points), 2 * bits)


def runs(modes, bodies):
    """Первые два вида серий занимают по 64 кода, остальные четыре — по 32."""
    data = bytearray()
    start = 0
    while start < len(modes):
        mode = modes[start]
        stop = min(start + (64 if mode < 128 else 32), len(modes))
        end = start + 1
        while end < stop and modes[end] == mode and (mode != 64 or bodies[end] == bodies[start]):
            end += 1
        data.append(mode + end - start - 1)
        if mode == 64:
            data.extend(bodies[start])
        elif mode:
            data.extend(b"".join(bodies[start:end]))
        start = end
    return data


def fit_link(pixels, restored, previous, modes, bodies, key, budget):
    """Цена изменения блока после масштабирования на монитор 1280×720.

    У 428×240 квадрат 4×4 превращается максимум в 12×12. UPLOAD — три слова команды
    и до 288 байтов точек. Заливка любого размера стоит 16 байтов. Соседние участки
    плеер соединяет, так что сумма цен отдельных блоков — верхняя оценка.
    """
    updated = (restored != previous).any(axis=(1, 2))
    detailed = updated & (restored != restored[:, :1]).any(axis=(1, 2))
    candidates = np.flatnonzero(detailed)
    keep = (budget - 16 * int(updated.sum())) // (300 - 16)
    if keep >= len(candidates):
        return
    # В первую очередь оставим детали, потеря которых дала бы наибольшую ошибку.
    src = pixels[candidates]
    solid = (src.sum(axis=1, keepdims=True) + 8) // 16
    cost = distance(src, solid).sum(axis=1)
    copy = np.zeros(len(candidates), dtype=bool)
    if not key:
        old = distance(src, previous[candidates]).sum(axis=1)
        copy = old <= cost
        cost = np.minimum(cost, old)
    gain = cost - distance(src, restored[candidates]).sum(axis=1)
    change = np.argsort(-gain, kind="stable")[max(0, keep):]
    leave = candidates[change[copy[change]]]
    modes[leave] = 0
    restored[leave] = previous[leave]
    fill = change[~copy[change]]
    indices = candidates[fill]
    modes[indices] = 64
    restored[indices] = solid[fill]
    for index, value in zip(indices, packed(solid[fill])):
        bodies[index] = value.tobytes()


def picture(raw, width, height, quality, previous, key=False, budget=0):
    """Результат кодирования вместе с точной копией того, что хранит декодер."""
    rgb = np.frombuffer(raw, np.uint8).reshape(height // 4, 4, width // 4, 4, 3)
    rgb = rgb.transpose(0, 2, 1, 3, 4).reshape(-1, 16, 3).astype(np.int32)
    pixels = (rgb * np.array([31, 63, 31], dtype=np.int32) + 127) // 255
    restored = pixels.copy()
    modes = np.full(len(pixels), 192, np.int32)
    bodies = [b""] * len(pixels)
    tolerance = ((100 - quality) * 0.32) ** 2 * 3
    if previous is not None and not key:
        # Сравниваем с восстановленной картинкой. При медленном движении ошибка не накапливается.
        delta = distance(pixels, previous)
        leave = delta.mean(axis=1) <= tolerance
        if leave.all():
            return b"", previous
        restored[leave] = previous[leave]
        modes[leave] = 0
        change = delta > tolerance
        edits = change.sum(axis=1)
    active = np.flatnonzero(modes)
    mean = (pixels[active].sum(axis=1, keepdims=True) + 8) // 16
    flat = distance(pixels[active], mean).mean(axis=1) <= tolerance
    plain = active[flat]
    restored[plain] = mean[flat]
    modes[plain] = 64
    for index, value in zip(plain, packed(mean[flat])):
        bodies[index] = value.tobytes()
    # Две или четыре краски. Сложные места останутся без потерь в RGB565.
    for count, mode, cost in [(2, 128, 2.0), (4, 160, 4.0)]:
        active = np.flatnonzero(modes == 192)
        if not len(active):
            break
        values, colors, maps = palette(pixels[active], count)
        ok = distance(pixels[active], values).mean(axis=1) <= tolerance * cost
        chosen = active[ok]
        modes[chosen] = mode
        restored[chosen] = values[ok]
        for index, paint, bits in zip(chosen, colors[ok], maps[ok]):
            bodies[index] = paint.tobytes() + bits.tobytes()
    if previous is not None and not key:
        # Маска точек и полные цвета только там, где это короче выбранного представления.
        sparse = ((modes == 128) & (edits < 2)) | ((modes == 160) & (edits < 5)) | ((modes == 192) & (edits < 15))
        patch = np.flatnonzero(sparse)
        modes[patch] = 224
        restored[patch] = np.where(change[patch, :, None], pixels[patch], previous[patch])
        masks = np.packbits(change[patch], axis=1, bitorder="little")
        for index, mask, colors in zip(patch, masks, packed(pixels[patch])):
            bodies[index] = mask.tobytes() + colors[change[index]].tobytes()
    full = np.flatnonzero(modes == 192)
    for index, values in zip(full, packed(pixels[full])):
        bodies[index] = values.tobytes()
    if previous is not None and budget:
        fit_link(pixels, restored, previous, modes, bodies, key, budget)
    return runs(modes.tolist(), bodies), restored


def encode(out, video, audio, width, height, quality, link=6.5):
    budget = int(link * 1_000_000 / FPS) if (width, height) == (428, 240) and quality < 100 else 0
    offsets = []
    out.write(bytes(HEADER.size))
    previous = None
    size = width * height * 3
    while raw := video.stdout.read(size):
        if len(raw) != size:
            raise ValueError("Оборван кадр FFmpeg")
        number = len(offsets)
        sound = b""
        if audio:
            count = (blocks(number + 1) - blocks(number)) * MP3
            sound = audio.stdout.read(count)
            if len(sound) != count or any(sound[i:i + 3] != b"\xff\xfb\x94" for i in range(0, count, MP3)):
                raise ValueError("Нужен поток MP3 стерео 48 кГц 128 кбит/с без тегов")
        # Раз в секунду обязательно даём независимую картинку.
        back = number % FPS
        image, previous = picture(raw, width, height, quality, previous, key=back == 0, budget=budget)
        offsets.append(out.tell())
        out.write(PACKET.pack(b"FR31", number, len(image), len(sound), back))
        out.write(sound)
        out.write(image)
    if video.wait() != 0 or not offsets:
        raise ValueError("FFmpeg не смог прочитать видео")
    index = out.tell()
    out.write(struct.pack("<4sI", b"IX31", len(offsets)))
    for offset in offsets:
        out.write(struct.pack("<Q", offset))
    out.seek(0)
    out.write(HEADER.pack(b"V31\x1a", 1, FPS, width, height, len(offsets), 48000 if audio else 0,
                          DELAY if audio else 0, b"B4", index))
    return len(offsets)


def convert(source, target, width=None, quality=86, silent=False, ffmpeg="ffmpeg", link=6.5):
    source, target = Path(source), Path(target)
    if source.resolve() == target.resolve():
        raise ValueError("Нужен отдельный выходной файл")
    if link != 0 and not 2.5 <= link <= 50:
        raise ValueError("Для LINK укажите от 2,5 до 50 МБ/с или 0 без ограничения")
    if (width is not None and width not in range(4, 513, 4)) or not 1 <= quality <= 100:
        raise ValueError("Ширина должна делиться на 4 и быть от 4 до 512, качество от 1 до 100")
    tool = Path(shutil.which(str(ffmpeg)) or ffmpeg)
    probe = tool.with_name("ffprobe" + tool.suffix)
    streams = json.loads(subprocess.check_output([probe, "-v", "error", "-show_streams", "-of", "json", source]))["streams"]
    picture = next((s for s in streams if s["codec_type"] == "video" and not s["disposition"]["attached_pic"]), None)
    if not picture:
        raise ValueError("Нет дорожки видео")
    sound = not silent and any(s["codec_type"] == "audio" for s in streams)
    aspect = picture["width"] / picture["height"]
    ratio = picture.get("sample_aspect_ratio", "1:1").split(":")
    if len(ratio) == 2 and int(ratio[0]) and int(ratio[1]):
        aspect *= int(ratio[0]) / int(ratio[1])
    if any(int(s.get("rotation", 0)) % 180 for s in picture.get("side_data_list", [])):
        aspect = 1 / aspect
    # Основной профиль — точно 16:9 при 240 строках, 107 блоков по горизонтали.
    # У исходника других пропорций останутся поля. --width выбирает произвольный размер.
    if width is None:
        width, height = 428, 240
    else:
        width = max(4, min(width, round(96 * aspect) * 4))
        height = max(4, min(384, round(width / aspect / 4) * 4))
    if (width, height) == (428, 240):
        scale = aspect * 9 / 16
        w = max(2, min(width, 2 * round(width * scale / 2)))
        h = max(2, min(height, 2 * round(height / scale / 2)))
    else:
        w, h = width, height
    common = [tool, "-nostdin", "-v", "error", "-i", source]
    vf = f"fps=24:start_time=0,scale={w}:{h}:flags=lanczos,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,setsar=1"
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        result = Path(tmp) / "movie.v31"
        with ExitStack() as stack, result.open("wb") as out:
            video = stack.enter_context(pipe([*common, "-map", f"0:{picture['index']}", "-vf", vf,
                                              "-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"]))
            audio = None
            if sound:
                audio = stack.enter_context(pipe([*common, "-map", "0:a:0", "-af", "aresample=48000:async=1:first_pts=0,apad",
                                                  "-ac", "2", "-ar", "48000", "-c:a", "libmp3lame", "-b:a", "128k",
                                                  "-reservoir", "0", "-write_xing", "0", "-id3v2_version", "0",
                                                  "-map_metadata", "-1", "-f", "mp3", "pipe:1"]))
            count = encode(out, video, audio, width, height, quality, link)
        os.replace(result, target)
    return count


def report(path):
    """Средняя скорость, пик в скользящем окне и размер пакета без индекса."""
    with path.open("rb") as file:
        magic, version, fps, width, height, frames, rate, _, codec, index = HEADER.unpack(file.read(HEADER.size))
        if (magic, version, fps, codec) != (b"V31\x1a", 1, FPS, b"B4") or not frames:
            raise ValueError("Неверный заголовок V31")
        window = deque(maxlen=fps)
        peak = largest = 0
        for i in range(frames):
            tag, number, image, sound, back = PACKET.unpack(file.read(PACKET.size))
            if tag != b"FR31" or number != i or back != i % fps:
                raise ValueError(f"Испорчен пакет {i}")
            file.seek(image + sound, os.SEEK_CUR)
            window.append(PACKET.size + image + sound)
            peak = max(peak, sum(window))
            largest = max(largest, window[-1])
        if file.tell() != index or file.read(4) != b"IX31" or index + 8 + frames * 8 != path.stat().st_size:
            raise ValueError("Неверный индекс")
    average = index * fps / frames
    print(f"{path}   {width}×{height}   {frames} кадров   {fps} к/с   {path.stat().st_size} байт")
    print(f"Поток {average * 8e-6:.3f} Мбит/с в среднем   максимум за {len(window)} кадров {peak * 8e-6:.3f} Мбит")
    print(f"Наибольший пакет {largest} байт   " + ("MP3 128 кбит/с" if rate else "без звука"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("target", type=Path, nargs="?")
    parser.add_argument("--width", type=int, help="Свой размер по ширине вместо профиля 16:9 с 240 строками")
    parser.add_argument("--quality", type=int, default=86)
    parser.add_argument("--silent", action="store_true")
    parser.add_argument("--link", type=float, default=6.5, help="Бюджет вывода на Tang в МБ/с для 428×240 (6.5, 0 без ограничения)")
    parser.add_argument("--info", action="store_true", help="Только показать параметры готового V31")
    parser.add_argument("--ffmpeg", default="ffmpeg")
    options = parser.parse_args()
    output = options.target or options.source.with_suffix(".v31")
    try:
        if options.info:
            report(options.source)
        else:
            convert(options.source, output, options.width, options.quality, options.silent, options.ffmpeg, options.link)
            report(output)
    except (OSError, ValueError, struct.error, subprocess.CalledProcessError) as why:
        parser.error(str(why))
