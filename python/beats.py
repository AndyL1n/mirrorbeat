"""
拍點偵測（只依賴 numpy，音訊解碼交給 ffmpeg）。

實作 Ellis (2007) "Beat Tracking by Dynamic Programming" 的三個步驟：
  1. 以 mel 頻譜的正向一階差分求 onset strength envelope
  2. 對 envelope 自相關 + log-normal 速度先驗，估出全曲 BPM
  3. 動態規劃找出一組「既落在 onset 上、間隔又貼近 BPM」的拍點

不用 librosa 是為了讓 PyInstaller 打包出來的執行檔不必塞進 numba / scipy / sklearn。
"""

import subprocess

import numpy as np

import pipeline as P

SR = 22050
HOP = 512
N_FFT = 2048
N_MELS = 64


# ---------------------------------------------------------------- 音訊解碼

def decode_audio(path, ffmpeg="ffmpeg", sr=SR):
    """用 ffmpeg 把任意音訊/影片解成單聲道 float32 波形。"""
    cmd = [str(ffmpeg), "-v", "error", *P.ff_input(path),
           "-f", "f32le", "-acodec", "pcm_f32le", "-ac", "1", "-ar", str(sr), "-"]
    proc = subprocess.run(cmd, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, **P._no_window())
    if proc.returncode != 0:
        raise RuntimeError("ffmpeg 解碼失敗: " + proc.stderr.decode("utf-8", "replace").strip())
    y = np.frombuffer(proc.stdout, dtype=np.float32).astype(np.float64)
    if y.size == 0:
        raise RuntimeError("音訊檔沒有可用的聲音資料")
    return y, sr


# ---------------------------------------------------------------- 頻譜工具

def _hz_to_mel(f):
    return 2595.0 * np.log10(1.0 + np.asarray(f, dtype=np.float64) / 700.0)


def _mel_to_hz(m):
    return 700.0 * (10.0 ** (np.asarray(m, dtype=np.float64) / 2595.0) - 1.0)


def _mel_filterbank(sr, n_fft, n_mels):
    """標準三角 mel 濾波器組，shape = (n_mels, n_fft//2+1)。"""
    n_bins = n_fft // 2 + 1
    fft_freqs = np.linspace(0.0, sr / 2.0, n_bins)
    mel_edges = np.linspace(_hz_to_mel(0.0), _hz_to_mel(sr / 2.0), n_mels + 2)
    hz_edges = _mel_to_hz(mel_edges)

    fb = np.zeros((n_mels, n_bins))
    for i in range(n_mels):
        lo, ctr, hi = hz_edges[i], hz_edges[i + 1], hz_edges[i + 2]
        if hi <= lo:
            continue
        left = (fft_freqs - lo) / max(ctr - lo, 1e-9)
        right = (hi - fft_freqs) / max(hi - ctr, 1e-9)
        fb[i] = np.clip(np.minimum(left, right), 0.0, None)
        area = hz_edges[i + 2] - hz_edges[i]
        if area > 0:
            fb[i] *= 2.0 / area          # Slaney 正規化，避免高頻band權重過大
    return fb


def _stft_mag(y, n_fft=N_FFT, hop=HOP):
    """回傳幅度頻譜，shape = (n_fft//2+1, n_frames)。中心對齊、反射補邊。"""
    pad = n_fft // 2
    yp = np.pad(y, pad, mode="reflect")
    n_frames = 1 + (len(yp) - n_fft) // hop
    if n_frames < 1:
        raise RuntimeError("音訊太短，無法分析拍點")
    window = np.hanning(n_fft + 1)[:-1]
    idx = np.arange(n_fft)[None, :] + hop * np.arange(n_frames)[:, None]
    frames = yp[idx] * window
    return np.abs(np.fft.rfft(frames, n=n_fft, axis=1)).T


# ---------------------------------------------------------------- onset

def onset_envelope(y, sr=SR, hop=HOP):
    """spectral flux：mel 頻譜取 dB 後的正向一階差分，對頻帶取平均。"""
    S = _stft_mag(y, N_FFT, hop)
    mel = _mel_filterbank(sr, N_FFT, N_MELS) @ S
    logmel = 10.0 * np.log10(np.maximum(mel, 1e-10))
    flux = np.diff(logmel, axis=1)
    env = np.maximum(flux, 0.0).mean(axis=0)
    env = np.concatenate([[0.0], env])          # 對齊回原本的 frame 數

    # 扣掉局部均值，壓掉長段漸強造成的基線漂移
    win = 16
    kernel = np.ones(win) / win
    baseline = np.convolve(env, kernel, mode="same")
    env = np.maximum(env - baseline, 0.0)

    if env.max() > 0:
        env /= env.max()
    return env


# ---------------------------------------------------------------- 速度估計

def estimate_tempo(env, sr=SR, hop=HOP, start_bpm=120.0, std_bpm=1.0,
                   min_bpm=40.0, max_bpm=240.0):
    """自相關 + log-normal 先驗。先驗防止抓成 2 倍 / 半速。"""
    n = len(env)
    x = env - env.mean()
    ac = np.correlate(x, x, mode="full")[n - 1:]
    if ac[0] > 0:
        ac = ac / ac[0]

    lags = np.arange(1, len(ac))
    bpms = 60.0 * sr / (hop * lags)
    ok = (bpms >= min_bpm) & (bpms <= max_bpm)
    if not ok.any():
        return start_bpm

    prior = np.exp(-0.5 * (np.log2(bpms / start_bpm) / std_bpm) ** 2)
    score = ac[1:] * prior
    score[~ok] = -np.inf
    k = int(np.argmax(score))

    # 自相關的 lag 是整數格，在 120 BPM 附近相鄰兩格就差約 5 BPM，
    # 直接取峰值會讓回報的速度明顯失真。用拋物線內插取次格精度。
    lag = float(lags[k])
    if 0 < k < len(score) - 1:
        y0, y1, y2 = score[k - 1], score[k], score[k + 1]
        denom = y0 - 2 * y1 + y2
        if np.isfinite(denom) and abs(denom) > 1e-12:
            delta = 0.5 * (y0 - y2) / denom
            if -1.0 < delta < 1.0:
                lag += delta
    return float(60.0 * sr / (hop * lag))


# ---------------------------------------------------------------- 動態規劃

def _beat_track_dp(env, period, tightness=100.0):
    """Ellis DP。period = 一拍幾個 frame。回傳 frame index 陣列。"""
    if period < 2:
        raise RuntimeError("估出的速度過快，無法追蹤拍點")

    local = env / (env.std(ddof=1) + 1e-9)

    # 候選的前一拍範圍：period/2 ~ 2*period
    back = np.arange(-int(np.round(2 * period)), -int(np.round(period / 2)) + 1)
    if len(back) == 0:
        back = np.array([-int(np.round(period))])
    txwt = -tightness * (np.log(-back / period) ** 2)

    n = len(local)
    cumscore = np.zeros(n)
    backlink = np.full(n, -1, dtype=int)
    first = max(int(np.round(2 * period)), 1)

    for i in range(n):
        j = i + back
        valid = j >= 0
        if not valid.any():
            cumscore[i] = local[i]
            continue
        scores = txwt[valid] + cumscore[j[valid]]
        k = int(np.argmax(scores))
        best = scores[k]
        cumscore[i] = local[i] + (best if i >= first else 0.0)
        backlink[i] = j[valid][k] if i >= first else -1

    # 從尾段的局部極大值起算，避免最後一拍被樂曲淡出拖走
    tail = cumscore[int(np.round(period)):]
    if tail.size == 0:
        tail = cumscore
    thresh = 0.5 * np.median(tail[tail > 0]) if np.any(tail > 0) else 0.0
    cands = np.flatnonzero(cumscore * (cumscore > thresh))
    tail_start = int(np.argmax(cumscore))
    if cands.size:
        tail_start = int(cands[-1])

    beats = []
    i = tail_start
    while i >= 0:
        beats.append(i)
        i = backlink[i]
    return np.array(beats[::-1], dtype=int)


# ---------------------------------------------------------------- 對外介面

def analyse(path, ffmpeg="ffmpeg", bpm_hint=None, tightness=100.0, progress=None):
    """
    回傳 (bpm, beat_times 秒陣列, duration 秒)。
    progress: 可選的 callable(文字)，給 GUI 顯示進度。
    """
    def say(msg):
        if progress:
            progress(msg)

    say("解碼音訊…")
    y, sr = decode_audio(path, ffmpeg)
    duration = len(y) / sr

    say("分析 onset…")
    env = onset_envelope(y, sr, HOP)

    if bpm_hint:
        bpm = float(bpm_hint)
        say(f"使用指定的 {bpm:.1f} BPM")
    else:
        say("估計速度…")
        bpm = estimate_tempo(env, sr, HOP)
        say(f"估計 {bpm:.1f} BPM")

    say("追蹤拍點…")
    period = 60.0 * sr / (HOP * bpm)
    frames = _beat_track_dp(env, period, tightness)
    times = frames * HOP / float(sr)
    times = times[(times >= 0) & (times <= duration)]
    return bpm, times, duration
