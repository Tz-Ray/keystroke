"""Word-level scoring of typo correctors.

Every record has a source (what was typed), a hypothesis (what a system
returned) and a target (what was meant). Source/target and source/hypothesis
are aligned word by word, allowing one word to become up to three and the
reverse. The two alignments are then cut into the smallest shared segments of
the source, and each segment is judged on its own:

    gold error   source differs from target
    true pos.    the system changed it, and now it matches the target
    false pos.   the system changed it, and it does not match the target
    false neg.   there was a gold error and it does not match the target

A wrong correction of a real error therefore counts against both precision
and recall.
"""

import unicodedata

import numpy as np

APOSTROPHES = str.maketrans({"\u2019": "'", "\u2018": "'", "\u02bc": "'"})
MAX_GROUP = 3


def _is_edge(ch):
    return unicodedata.category(ch)[0] in "PS"


def words(text, strict=False):
    """Split text into the words that are compared.

    By default case, apostrophe style and punctuation around words are
    ignored. With strict=True all three count.
    """
    text = unicodedata.normalize("NFC", text)
    if strict:
        return text.split()
    out = []
    for tok in text.translate(APOSTROPHES).split():
        start, end = 0, len(tok)
        while start < end and _is_edge(tok[start]):
            start += 1
        while end > start and _is_edge(tok[end - 1]):
            end -= 1
        if start < end:
            out.append(tok[start:end].lower().replace("i\u0307", "i"))
    return out


def _myers(a, b):
    """Edit distance between two non-empty strings, one machine word per column
    of the usual table (Myers 1999, Hyyro's form)."""
    peq = {}
    for i, ch in enumerate(a):
        peq[ch] = peq.get(ch, 0) | (1 << i)
    mask = (1 << len(a)) - 1
    last = 1 << (len(a) - 1)
    pv, mv, score = mask, 0, len(a)
    for ch in b:
        eq = peq.get(ch, 0)
        xv = eq | mv
        xh = (((eq & pv) + pv) ^ pv) | eq
        ph = mv | ~(xh | pv)
        mh = pv & xh
        if ph & last:
            score += 1
        elif mh & last:
            score -= 1
        ph = (ph << 1) | 1
        pv = ((mh << 1) | ~(xv | ph)) & mask
        mv = ph & xv & mask
    return score


def levenshtein(a, b):
    """Edit distance between two strings or two lists."""
    if a == b:
        return 0
    if isinstance(a, str) and a and b:
        return _myers(a, b)
    if len(a) < len(b):
        a, b = b, a
    prev = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        cur = [i]
        for j, y in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (x != y)))
        prev = cur
    return prev[-1]


def _cost(a, b):
    """Cost of aligning the words a with the words b, or None if not allowed."""
    if not a or not b:
        return 1.5
    if a == b:
        return 0.0
    x, y = "".join(a), "".join(b)
    longest = max(len(x), len(y))
    single = len(a) == 1 and len(b) == 1
    if not single and abs(len(x) - len(y)) > max(1, 0.4 * longest):
        return None
    dist = levenshtein(x, y)
    if single:
        return 1.0 + dist / longest
    # A split or merge is only believed when the letters mostly agree.
    if dist > max(1, 0.4 * longest):
        return None
    return 1.0 + dist / longest + 0.25 * (max(len(a), len(b)) - 1)


def align(src, other):
    """Chunks (i1, i2, j1, j2) that map src[i1:i2] to other[j1:j2], in order."""
    # Words that already agree at either end need no search.
    head, limit = 0, min(len(src), len(other))
    while head < limit and src[head] == other[head]:
        head += 1
    tail = 0
    while tail < limit - head and src[-1 - tail] == other[-1 - tail]:
        tail += 1
    n, m = len(src), len(other)
    chunks = [(i, i + 1, i, i + 1) for i in range(head)]
    middle = _search(src[head : n - tail], other[head : m - tail])
    chunks += [(i1 + head, i2 + head, j1 + head, j2 + head) for i1, i2, j1, j2 in middle]
    chunks += [(n - k, n - k + 1, m - k, m - k + 1) for k in range(tail, 0, -1)]
    return chunks


def _search(src, other):
    n, m = len(src), len(other)
    ops = [(1, 1), (1, 0), (0, 1)]
    ops += [(k, 1) for k in range(2, MAX_GROUP + 1)]
    ops += [(1, k) for k in range(2, MAX_GROUP + 1)]
    inf = float("inf")
    best = [[inf] * (m + 1) for _ in range(n + 1)]
    back = [[None] * (m + 1) for _ in range(n + 1)]
    best[0][0] = 0.0
    # Long inputs are only searched near the diagonal.
    band = max(8, abs(n - m) + 8)
    for i in range(n + 1):
        centre = i * m // n if n else 0
        lo, hi = (0, m) if n <= 1 else (max(0, centre - band), min(m, centre + band))
        for j in range(lo, hi + 1):
            if best[i][j] == inf:
                continue
            for di, dj in ops:
                a, b = i + di, j + dj
                if a > n or b > m:
                    continue
                c = _cost(src[i:a], other[j:b])
                if c is not None and best[i][j] + c < best[a][b]:
                    best[a][b] = best[i][j] + c
                    back[a][b] = (i, j)
    chunks, i, j = [], n, m
    while i or j:
        pi, pj = back[i][j]
        chunks.append((pi, i, pj, j))
        i, j = pi, pj
    return chunks[::-1]


def _span(i1, i2):
    # Source positions: word k is slot 2k+1, the gap before it slot 2k.
    return (2 * i1, 2 * i1) if i1 == i2 else (2 * i1 + 1, 2 * i2 - 1)


def segments(src, hyp, tgt):
    """List of (source words, hypothesis words, target words)."""
    chunks = []
    for side, other in ((0, hyp), (1, tgt)):
        for i1, i2, j1, j2 in align(src, other):
            chunks.append((*_span(i1, i2), side, other[j1:j2]))
    chunks.sort(key=lambda c: (c[0], c[1], c[2]))  # stable, keeps insert order
    out = []
    end = -1
    for lo, hi, side, part in chunks:
        if lo > end:
            out.append([lo, hi, [], []])
            end = hi
        else:
            end = max(end, hi)
            out[-1][1] = end
        out[-1][2 + side].extend(part)
    return [([src[s // 2] for s in range(lo, hi + 1) if s % 2], h, t) for lo, hi, h, t in out]


def score_record(source, output, target, suggestions=None, strict=False):
    """Counts for one record. Sums of these counts give every metric.

    suggestions is a ranked list for a single-word record, else None.
    """
    src, hyp, tgt = words(source, strict), words(output, strict), words(target, strict)
    c = dict.fromkeys(FIELDS, 0)
    c["src_words"] = len(src)
    c["tgt_words"] = len(tgt)
    c["err_before"] = levenshtein(src, tgt)
    c["err_after"] = levenshtein(hyp, tgt)
    for s, h, t in segments(src, hyp, tgt):
        error = s != t
        if not error:
            c["correct_words"] += len(s)
        if h != s:
            if h == t:
                c["tp"] += 1
            else:
                c["fp"] += 1
                if not error:
                    c["false_alarms"] += max(1, len(s))
        if error and h != t:
            c["fn"] += 1
    if suggestions is not None:
        goal = words(target, strict)
        ranked = [words(s, strict) for s in suggestions]
        c["n_single"] = 1
        for k in (1, 3, 10):
            c[f"top{k}"] = int(goal in ranked[:k])
    return c


FIELDS = (
    "src_words", "tgt_words", "err_before", "err_after", "tp", "fp", "fn",
    "correct_words", "false_alarms", "n_single", "top1", "top3", "top10",
)
METRICS = (
    "wer_before", "wer_after", "err_removed", "precision", "recall", "f05", "f1",
    "fa_per_1000", "top1", "top3", "top10",
)


def _div(a, b):
    a, b = np.asarray(a, float), np.asarray(b, float)
    return np.divide(a, b, out=np.full(np.broadcast(a, b).shape, np.nan), where=b != 0)


def _derive(t):
    """Metrics from summed counts; works on scalars and on arrays."""
    p = _div(t["tp"], t["tp"] + t["fp"])
    r = _div(t["tp"], t["tp"] + t["fn"])

    def f(beta):
        b2 = beta * beta
        den = (1 + b2) * t["tp"] + b2 * t["fn"] + t["fp"]
        return _div((1 + b2) * t["tp"], den)

    return {
        "wer_before": _div(t["err_before"], t["tgt_words"]),
        "wer_after": _div(t["err_after"], t["tgt_words"]),
        "err_removed": _div(t["err_before"] - t["err_after"], t["err_before"]),
        "precision": p,
        "recall": r,
        "f05": f(0.5),
        "f1": f(1.0),
        "fa_per_1000": 1000 * _div(t["false_alarms"], t["correct_words"]),
        "top1": _div(t["top1"], t["n_single"]),
        "top3": _div(t["top3"], t["n_single"]),
        "top10": _div(t["top10"], t["n_single"]),
    }


def _matrix(counts):
    return np.array([[c[f] for f in FIELDS] for c in counts], float)


def _resample(n, samples, seed):
    return np.random.default_rng(seed).integers(0, n, (samples, n))


def _boot(matrix, idx):
    totals = np.stack([matrix[row].sum(axis=0) for row in idx])
    return _derive({f: totals[:, k] for k, f in enumerate(FIELDS)})


def _clean(x):
    x = float(x)
    return None if np.isnan(x) else x


def _interval(values):
    values = values[~np.isnan(values)]
    if not len(values):
        return None
    return [float(v) for v in np.percentile(values, [2.5, 97.5])]


def summarise(counts, latencies_ms=None, samples=1000, seed=0):
    """Metrics over records, each with a 95% bootstrap interval.

    latencies_ms holds one value per record: milliseconds per source word.
    Undefined metrics (nothing to divide by) are None.
    """
    matrix = _matrix(counts)
    totals = {f: matrix[:, k].sum() for k, f in enumerate(FIELDS)}
    point = _derive(totals)
    out = {"n": len(counts), "totals": {k: int(v) for k, v in totals.items()}}
    boot = _boot(matrix, _resample(len(counts), samples, seed)) if samples else None
    for name in METRICS:
        out[name] = _clean(point[name])
        if samples:
            out[name + "_ci"] = _interval(boot[name])
    if latencies_ms:
        out["latency_ms_median"] = float(np.median(latencies_ms))
        out["latency_ms_p95"] = float(np.percentile(latencies_ms, 95))
    return out


def paired_bootstrap(counts_a, counts_b, metric, samples=1000, seed=0):
    """Difference a - b on the same records, resampled together.

    Returns the difference, its 95% interval and a two-sided bootstrap p value.
    """
    if len(counts_a) != len(counts_b):
        raise ValueError("paired bootstrap needs the same records for both systems")
    a, b = _matrix(counts_a), _matrix(counts_b)
    idx = _resample(len(counts_a), samples, seed)
    diffs = _boot(a, idx)[metric] - _boot(b, idx)[metric]
    diffs = diffs[~np.isnan(diffs)]
    pa = _derive({f: a[:, k].sum() for k, f in enumerate(FIELDS)})[metric]
    pb = _derive({f: b[:, k].sum() for k, f in enumerate(FIELDS)})[metric]
    if not len(diffs):
        return {"diff": _clean(pa - pb), "ci": None, "p": None}
    tail = min((diffs <= 0).mean(), (diffs >= 0).mean())
    return {
        "diff": _clean(pa - pb),
        "ci": _interval(diffs),
        "p": float(min(1.0, 2 * tail)),
    }
