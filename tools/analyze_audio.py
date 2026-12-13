"""Analisa os dumps PCM do runtime (i16 LE, estereo 44100) e gera WAVs.

Uso: python tools/analyze_audio.py
"""
import math
import struct
import sys
import wave

RATE = 44100


def read_pcm(path):
    data = open(path, "rb").read()
    n = len(data) // 2
    s = struct.unpack("<%dh" % n, data[: n * 2])
    # mono = media L/R
    mono = [(s[i] + s[i + 1]) // 2 for i in range(0, n - 1, 2)]
    return s, mono


def write_wav(src, dst):
    data = open(src, "rb").read()
    with wave.open(dst, "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(data)


def rms(x):
    if not x:
        return 0.0
    return math.sqrt(sum(v * v for v in x) / len(x))


def zcr(x):
    if len(x) < 2:
        return 0
    c = 0
    prev = x[0]
    for v in x[1:]:
        if (v >= 0) != (prev >= 0):
            c += 1
        prev = v
    return c


def goertzel(x, freq, rate=RATE):
    # potencia normalizada na frequencia
    n = len(x)
    k = int(0.5 + n * freq / rate)
    w = 2.0 * math.pi * k / n
    c = 2.0 * math.cos(w)
    s0 = s1 = s2 = 0.0
    for v in x:
        s0 = v + c * s1 - s2
        s2 = s1
        s1 = s0
    power = s1 * s1 + s2 * s2 - c * s1 * s2
    return power / (n * n)


def dominant(x, lo=50, hi=4000, step=25):
    best_f, best_p = 0, -1.0
    f = lo
    while f <= hi:
        p = goertzel(x, f)
        if p > best_p:
            best_p, best_f = p, f
        f += step
    return best_f, best_p


def analyze(path, label):
    s, mono = read_pcm(path)
    dur = len(mono) / RATE
    peak = max((abs(v) for v in mono), default=0)
    print(f"== {label}: {dur:.2f}s, peak={peak}, rms={rms(mono):.1f}")
    print("  t(s)  rms   peak  zcr/s  f_dom(Hz)")
    win = 2048
    for t in range(20, min(int(dur), 50), 1):
        seg = mono[t * RATE : (t + 1) * RATE]
        if not seg:
            continue
        w = seg[:8000]  # ~0.18s para FFT barata
        f, p = dominant(w)
        z = zcr(seg[:RATE]) / max(1, len(seg[:RATE]) / RATE)
        print(f"  {t:4d} {rms(seg):6.0f} {max(abs(v) for v in seg):6d} {z:7.0f} {f:8d}")


if __name__ == "__main__":
    for src, dst, name in [
        ("analysis/audio_spu.pcm", "analysis/audio_spu.wav", "SPU"),
        ("analysis/audio_mix.pcm", "analysis/audio_mix.wav", "MIX"),
    ]:
        try:
            write_wav(src, dst)
            print(f"wav: {dst}")
            analyze(src, name)
        except FileNotFoundError:
            print(f"faltou {src}")
