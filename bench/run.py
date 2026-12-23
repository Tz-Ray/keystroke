"""Run correctors over benchmark sets and score them.

    python bench/run.py --systems symspell,hunspell --sets x.dev,y.dev --out bench/results/name.json

Sets are names under bench/data (or paths to .jsonl files). Outputs are cached
per system version and set contents, so a rerun only does what is new.
"""

import argparse
import hashlib
import json
import os
import sys
import time
import traceback
from concurrent.futures import ProcessPoolExecutor, as_completed
from concurrent.futures.process import BrokenProcessPool
from functools import lru_cache
from pathlib import Path

import metrics
from systems import BENCH, get_system

CACHE = BENCH / "cache" / "results"


def resolve_set(name, final):
    path = Path(name)
    if not name.endswith(".jsonl"):
        path = BENCH / "data" / f"{name}.jsonl"
    names = (path.name.lower(), path.resolve().name.lower())
    if not final and any(n.endswith(".test.jsonl") for n in names):
        raise SystemExit(f"refusing to read the test set {path.name} without --final")
    if not path.is_file():
        raise SystemExit(f"no such set: {name}")
    return path


def read_set(path):
    lines = path.read_text(encoding="utf-8").split("\n")
    return [dict(json.loads(line), key=str(i)) for i, line in enumerate(lines) if line.strip()]


def set_hash(path):
    return hashlib.sha1(path.read_bytes()).hexdigest()[:12]


def sample(records, limit):
    """The same pseudo-random subset for every system.

    Records are always put in the same shuffled order, so a smaller sample is
    the start of a larger one.
    """
    order = sorted(records, key=lambda r: hashlib.sha1(str(r["id"]).encode()).hexdigest())
    return order if limit is None else order[:limit]


def is_single(records):
    return all(len(r["text"].split()) == 1 and len(r["target"].split()) == 1 for r in records)


def select(path, lang, limit):
    return sample([r for r in read_set(path) if r["lang"] == lang], limit)


@lru_cache(maxsize=2)
def loaded(name, lang):
    """One instance per process, so dictionaries are not reloaded for each set."""
    return get_system(name)


def cache_path(system, path, lang):
    return CACHE / f"{system.name}-{system.version()}-{set_hash(path)}-{lang}.json"


def load_cache(file):
    try:
        return json.loads(file.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}


def save_cache(file, data):
    file.parent.mkdir(parents=True, exist_ok=True)
    tmp = file.with_suffix(f".{os.getpid()}.tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    tmp.replace(file)


def run_unit(name, path, lang, limit, fresh=False):
    """Fill the cache for one system on one set and language."""
    system = loaded(name, lang)
    records = select(path, lang, limit)
    single = is_single(records)
    file = cache_path(system, path, lang)
    done = {} if fresh else load_cache(file)
    todo = [r for r in records if r["key"] not in done]
    if not todo:
        return 0
    system.load(lang)
    # Warm up, untimed: a system may have to build something for each keyboard.
    for r in {(r["layout"], r.get("active")): r for r in todo}.values():
        system.prepare(r)
        system.correct("the", lang, r["layout"])
    saved = time.monotonic()
    for r in todo:
        text, layout = r["text"], r["layout"]
        system.forget()
        system.prepare(r)
        start = time.perf_counter()
        output = system.correct(text, lang, layout)
        elapsed = (time.perf_counter() - start) * 1000
        done[r["key"]] = {
            "output": output,
            "ms": elapsed / max(1, len(text.split())),
            "suggestions": system.suggest(text, lang, layout) if single else None,
        }
        if time.monotonic() - saved > 30:
            save_cache(file, done)
            saved = time.monotonic()
    save_cache(file, done)
    return len(todo)


def score(system, path, lang, limit, strict, pool=None):
    records = select(path, lang, limit)
    done = load_cache(cache_path(system, path, lang))
    columns = (
        [r["text"] for r in records],
        [done[r["key"]]["output"] for r in records],
        [r["target"] for r in records],
        [done[r["key"]]["suggestions"] for r in records],
        [strict] * len(records),
    )
    if pool is None:
        counts = list(map(metrics.score_record, *columns))
    else:
        counts = list(pool.map(metrics.score_record, *columns, chunksize=8))
    latencies = [done[r["key"]]["ms"] for r in records]
    return {r["key"]: c for r, c in zip(records, counts)}, latencies


def compare(reference, other, samples):
    keys = [k for k in reference if k in other]
    a, b = [reference[k] for k in keys], [other[k] for k in keys]
    out = {"n": len(keys)}
    for metric in ("err_removed", "f05", "fa_per_1000", "top1"):
        result = metrics.paired_bootstrap(a, b, metric, samples)
        if result["diff"] is not None:
            out[metric] = result
    return out


def _fmt(value, scale=1.0, digits=1):
    return "-" if value is None else f"{value * scale:.{digits}f}"


def _with_ci(row, name, scale=100.0):
    text = _fmt(row.get(name), scale)
    ci = row.get(name + "_ci")
    if row.get(name) is not None and ci:
        text += f" [{ci[0] * scale:.1f}, {ci[1] * scale:.1f}]"
    return text


def markdown(results, comparisons, meta):
    lines = [
        "# Benchmark results",
        "",
        "WER, errors removed, precision, recall, F and top-k are percentages. Brackets are",
        "95% bootstrap intervals. FA/1000 is correct words changed per 1,000 correct words.",
        "Latency is milliseconds per word, one thread per system.",
    ]
    if meta["strict"]:
        lines.append("Strict comparison: case and punctuation count.")
    if meta["limit"]:
        lines.append(
            f"At most {meta['limit']} records per set for English and "
            f"{meta['limit_other'] or meta['limit']} per other language, the same for every system."
        )
    if meta["slow_limit"]:
        lines.append(
            f"Slow systems ran on {meta['slow_limit']} (English) and {meta['slow_limit_other']} (other) "
            "of those records; the subset tables put every system on them."
        )
    groups = dict.fromkeys((r["set"], r["lang"], r["sample"]) for r in results)
    for group in groups:
        rows = [r for r in results if (r["set"], r["lang"], r["sample"]) == group]
        scored = [r for r in rows if "error" not in r]
        single = any(r["top1"] is not None for r in scored)
        head = ["system", "n", "WER before", "WER after", "errors removed", "P", "R", "F0.5", "F1", "FA/1000"]
        if single:
            head += ["top1", "top3", "top10"]
        head += ["ms median", "ms p95"]
        subset = ", subset" if group[2] == "subset" else ""
        lines += ["", f"## {group[0]} ({group[1]}{subset})", ""]
        lines.append("| " + " | ".join(head) + " |")
        lines.append("|" + "---|" * len(head))
        for r in rows:
            if "error" in r:
                lines.append(f"| {r['system']} | failed: {r['error']} |" + " |" * (len(head) - 2))
                continue
            cells = [r["system"], str(r["n"]), _fmt(r["wer_before"], 100), _fmt(r["wer_after"], 100)]
            cells += [_with_ci(r, "err_removed"), _fmt(r["precision"], 100), _fmt(r["recall"], 100)]
            cells += [_with_ci(r, "f05"), _fmt(r["f1"], 100), _fmt(r["fa_per_1000"])]
            if single:
                cells += [_fmt(r[k], 100) for k in ("top1", "top3", "top10")]
            cells += [_fmt(r.get("latency_ms_median"), 1, 3), _fmt(r.get("latency_ms_p95"), 1, 3)]
            lines.append("| " + " | ".join(cells) + " |")
    if comparisons:
        ref = comparisons[0]["reference"]
        lines += ["", f"## Paired bootstrap: {ref} minus the others", ""]
        lines += ["| set | lang | system | n | errors removed | p | F0.5 | p |", "|---|---|---|---|---|---|---|---|"]
        for c in comparisons:
            cells = [c["set"], c["lang"], c["system"], str(c["n"])]
            for metric in ("err_removed", "f05"):
                d = c.get(metric)
                cells += [_fmt(d["diff"], 100), _fmt(d["p"], 1, 3)] if d else ["-", "-"]
            lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def run_parallel(units, jobs, fresh):
    """Yields (unit, new records, error) for every unit.

    A worker that crashes takes its whole pool with it. The units that were left
    are then tried again, each in a process of its own.
    """
    left = []
    with ProcessPoolExecutor(jobs) as pool:
        futures = {pool.submit(run_unit, *u, fresh): u for u in units}
        for future in as_completed(futures):
            error = future.exception()
            if isinstance(error, BrokenProcessPool):
                left.append(futures[future])
            else:
                yield futures[future], None if error else future.result(), error
    for i in range(0, len(left), jobs):
        pools = [(unit, ProcessPoolExecutor(1)) for unit in left[i : i + jobs]]
        started = [(unit, pool, pool.submit(run_unit, *unit, fresh)) for unit, pool in pools]
        for unit, pool, future in started:
            error = future.exception()
            pool.shutdown()
            yield unit, None if error else future.result(), error


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--systems", required=True, help="comma separated")
    ap.add_argument("--sets", required=True, help="comma separated, e.g. x.dev,y.dev")
    ap.add_argument("--langs", help="comma separated")
    ap.add_argument("--limit", type=int, help="records per set for English")
    ap.add_argument("--limit-other", type=int, help="per set and other language (default: --limit)")
    ap.add_argument("--slow-limit", type=int, help="English records for slow systems")
    ap.add_argument("--slow-limit-other", type=int, help="other languages, slow systems")
    ap.add_argument("--jobs", type=int, default=1)
    ap.add_argument("--out", required=True)
    ap.add_argument("--final", action="store_true", help="allow *.test.jsonl")
    ap.add_argument("--strict", action="store_true", help="count case and punctuation")
    ap.add_argument("--samples", type=int, default=1000, help="bootstrap samples")
    ap.add_argument("--compare", default="keystroke", help="reference system for paired tests")
    ap.add_argument("--fresh", action="store_true", help="ignore cached outputs")
    args = ap.parse_args(argv)

    paths = [resolve_set(s, args.final) for s in args.sets.split(",") if s]
    names = [s for s in args.systems.split(",") if s]
    systems = {n: get_system(n) for n in names}
    wanted = args.langs.split(",") if args.langs else None
    groups = []
    for path in paths:
        langs = sorted({r["lang"] for r in read_set(path)})
        groups += [(path, lang) for lang in langs if wanted is None or lang in wanted]
    def limit_for(lang, slow=False):
        main_limit = args.limit if lang == "en" or args.limit_other is None else args.limit_other
        if not slow:
            return main_limit
        small = args.slow_limit if lang == "en" else args.slow_limit_other
        limits = [x for x in (main_limit, small) if x is not None]
        return min(limits) if limits else None

    units = [
        (n, p, lang, limit_for(lang, systems[n].is_slow(lang)))
        for n in names
        for p, lang in sorted(groups, key=lambda g: g[1])
        if systems[n].supports(lang)
    ]

    failed = {}

    def report(unit, count=None, error=None):
        name, path, lang = unit[:3]
        if error is not None:
            failed[name, path, lang] = f"{type(error).__name__}: {error}".replace("\n", " ").replace("|", "/")[:120]
            traceback.print_exception(error)
        state = "failed" if error is not None else f"{count} new"
        print(f"{name:12} {path.stem:24} {lang:3} {state}", file=sys.stderr, flush=True)

    if args.jobs > 1:
        for unit, count, error in run_parallel(units, args.jobs, args.fresh):
            report(unit, count, error)
    else:
        for unit in units:
            try:
                report(unit, run_unit(*unit, args.fresh))
            except Exception as error:  # one broken system must not lose the rest
                report(unit, error=error)

    results, comparisons = [], []
    scorers = ProcessPoolExecutor(args.jobs) if args.jobs > 1 else None
    for path, lang in groups:
        size = len(select(path, lang, limit_for(lang)))
        small = len(select(path, lang, limit_for(lang, slow=True)))
        chosen = [n for n in names if systems[n].supports(lang)]
        # "all" is the full sample. "subset" is the smaller one that the slow
        # systems ran on, with every other system scored on the same records.
        blocks = [("all", limit_for(lang), [n for n in chosen if small == size or not systems[n].is_slow(lang)])]
        if small < size and any(systems[n].is_slow(lang) for n in chosen):
            blocks.append(("subset", limit_for(lang, slow=True), chosen))
        for sampled, limit, members in blocks:
            per_system = {}
            for name in members:
                system = systems[name]
                row = {
                    "set": path.stem, "lang": lang, "sample": sampled,
                    "system": name, "version": system.version(),
                }
                if (name, path, lang) in failed:
                    results.append(dict(row, error=failed[name, path, lang]))
                    continue
                counts, latencies = score(system, path, lang, limit, args.strict, scorers)
                per_system[name] = counts
                row["set_hash"] = set_hash(path)
                row.update(metrics.summarise(list(counts.values()), latencies, args.samples))
                results.append(row)
            if args.compare in per_system:
                for name, counts in per_system.items():
                    if name != args.compare:
                        result = compare(per_system[args.compare], counts, args.samples)
                        comparisons.append(
                            dict(
                                set=path.stem, lang=lang, sample=sampled,
                                reference=args.compare, system=name, **result,
                            )
                        )

    if scorers is not None:
        scorers.shutdown()
    meta = {
        "limit": args.limit, "limit_other": args.limit_other, "slow_limit": args.slow_limit,
        "slow_limit_other": args.slow_limit_other, "strict": args.strict,
        "bootstrap_samples": args.samples,
    }
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    data = {"meta": meta, "results": results, "comparisons": comparisons}
    out.write_text(json.dumps(data, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    table = markdown(results, comparisons, meta)
    out.with_suffix(".md").write_text(table, encoding="utf-8")
    print(table)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
