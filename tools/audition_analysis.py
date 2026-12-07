import math
import sys
import wave
from pathlib import Path


def read_wav(path):
    with wave.open(str(path), "rb") as w:
        assert w.getnchannels() == 2 and w.getsampwidth() == 3, (path, w.getparams())
        sr = w.getframerate()
        raw = w.readframes(w.getnframes())
    vals = []
    for i in range(0, len(raw), 3):
        v = raw[i] | (raw[i + 1] << 8) | (raw[i + 2] << 16)
        if v & 0x800000:
            v -= 1 << 24
        vals.append(v / 8388608.0)
    mono = [(vals[i] + vals[i + 1]) * 0.5 for i in range(0, len(vals), 2)]
    return sr, mono


def fft(x):
    n = len(x)
    j = 0
    for i in range(1, n):
        bit = n >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j ^= bit
        if i < j:
            x[i], x[j] = x[j], x[i]
    length = 2
    while length <= n:
        ang = -2 * math.pi / length
        wlen = complex(math.cos(ang), math.sin(ang))
        for i in range(0, n, length):
            w = 1 + 0j
            for j in range(i, i + length // 2):
                u = x[j]
                v = x[j + length // 2] * w
                x[j] = u + v
                x[j + length // 2] = u - v
                w *= wlen
        length <<= 1
    return x


def spectrum(path):
    sr, x = read_wav(path)
    n = 4096
    hop = 2048
    win = [0.5 - 0.5 * math.cos(2 * math.pi * i / (n - 1)) for i in range(n)]
    power = [0.0] * (n // 2 + 1)
    frames = 0
    start = 0
    while start + n <= len(x):
        frame = [complex(x[start + i] * win[i], 0) for i in range(n)]
        out = fft(frame)
        for k in range(n // 2 + 1):
            power[k] += abs(out[k]) ** 2
        frames += 1
        start += hop
    power = [p / max(frames, 1) for p in power]
    freqs = [k * sr / n for k in range(n // 2 + 1)]
    total = sum(power)
    centroid = sum(f * p for f, p in zip(freqs, power)) / total if total else 0
    low = sum(p for f, p in zip(freqs, power) if 60 <= f < 250)
    mid = sum(p for f, p in zip(freqs, power) if 250 <= f < 2000)
    low_mid_db = 10 * math.log10(low / mid) if low > 0 and mid > 0 else float("-inf")
    return {
        "centroid": centroid,
        "low_mid_db": low_mid_db,
        "rms": math.sqrt(sum(v * v for v in x) / len(x)),
        "frames": frames,
        "sr": sr,
    }


if __name__ == "__main__":
    for path in sys.argv[1:]:
        r = spectrum(path)
        print(
            f"{Path(path).name}: centroid {r['centroid']:.0f} Hz, "
            f"low-mid {r['low_mid_db']:+.1f} dB, rms {r['rms']:.4f}, "
            f"frames {r['frames']} @ {r['sr']} Hz"
        )
