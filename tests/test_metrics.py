"""Hand-worked cases for bench/metrics.py."""

import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "bench"))

import metrics  # noqa: E402


def score(source, output, target, **kw):
    return metrics.score_record(source, output, target, **kw)


def counts(c):
    return c["tp"], c["fp"], c["fn"]


def test_words_ignore_case_and_outer_punctuation():
    assert metrics.words('"Hello," she said... ok?') == ["hello", "she", "said", "ok"]
    assert metrics.words("don\u2019t") == ["don't"]
    assert metrics.words("Hello, you", strict=True) == ["Hello,", "you"]


def test_perfect_correction():
    c = score("teh cat szt", "the cat sat", "the cat sat")
    assert counts(c) == (2, 0, 0)
    assert (c["err_before"], c["err_after"], c["tgt_words"]) == (2, 0, 3)
    assert c["correct_words"] == 1 and c["false_alarms"] == 0


def test_system_that_changes_nothing():
    c = score("teh cat szt", "teh cat szt", "the cat sat")
    assert counts(c) == (0, 0, 2)
    m = metrics.summarise([c], samples=0)
    assert m["wer_before"] == m["wer_after"] == pytest.approx(2 / 3)
    assert m["err_removed"] == 0
    assert m["precision"] is None  # it proposed nothing
    assert m["recall"] == 0 and m["f1"] == 0 and m["fa_per_1000"] == 0


def test_wrong_correction_counts_against_both():
    c = score("teh cat", "ten cat", "the cat")
    assert counts(c) == (0, 1, 1)
    assert c["false_alarms"] == 0  # the word was not correct to begin with


def test_false_alarm_on_clean_text():
    c = score("the cat sat down", "the car sat down", "the cat sat down")
    assert counts(c) == (0, 1, 0)
    assert (c["correct_words"], c["false_alarms"]) == (4, 1)
    m = metrics.summarise([c], samples=0)
    assert m["fa_per_1000"] == 250
    assert m["err_removed"] is None


def test_split_fixed():
    # missed space bar: one word must become two
    c = score("in thecat box", "in the cat box", "in the cat box")
    assert counts(c) == (1, 0, 0)
    assert (c["err_before"], c["err_after"]) == (2, 0)  # one substitution, one insertion
    assert c["correct_words"] == 2


def test_split_missed_and_split_wrong():
    assert counts(score("thecat", "thecat", "the cat")) == (0, 0, 1)
    assert counts(score("thecat", "the car", "the cat")) == (0, 1, 1)


def test_merge_fixed():
    # stray space: two words must become one
    c = score("a key board here", "a keyboard here", "a keyboard here")
    assert counts(c) == (1, 0, 0)
    assert c["err_after"] == 0 and c["correct_words"] == 2


def test_merge_that_should_not_have_happened():
    c = score("some times we go", "sometimes we go", "some times we go")
    assert counts(c) == (0, 1, 0)
    assert c["false_alarms"] == 2  # both joined words were correct


def test_partial_fix():
    c = score("teh quikc fox", "the quikc fox", "the quick fox")
    assert counts(c) == (1, 0, 1)
    m = metrics.summarise([c], samples=0)
    assert m["precision"] == 1 and m["recall"] == 0.5
    assert m["f1"] == pytest.approx(2 / 3)
    assert m["f05"] == pytest.approx(5 / 6)
    assert m["err_removed"] == 0.5


def test_inserted_and_deleted_words():
    assert counts(score("the cat", "the big cat", "the cat")) == (0, 1, 0)
    assert counts(score("the the cat", "the cat", "the cat")) == (1, 0, 0)


def test_strict_counts_case():
    assert counts(score("paris", "paris", "Paris")) == (0, 0, 0)
    assert counts(score("paris", "paris", "Paris", strict=True)) == (0, 0, 1)


def test_top_k():
    c = score("teh", "ten", "the", suggestions=["ten", "tea", "The"])
    assert (c["n_single"], c["top1"], c["top3"], c["top10"]) == (1, 0, 1, 1)
    m = metrics.summarise([c, score("teh", "the", "the", suggestions=["the"])], samples=0)
    assert m["top1"] == 0.5 and m["top3"] == 1


def test_align_keeps_neighbouring_errors_apart():
    assert metrics.align(["teh", "cst"], ["the", "cat"]) == [(0, 1, 0, 1), (1, 2, 1, 2)]


def test_bootstrap_interval_and_pairing():
    good = [score("teh", "the", "the") for _ in range(20)]
    half = [score("teh", "the" if i % 2 else "teh", "the") for i in range(20)]
    m = metrics.summarise(half, latencies_ms=[1.0] * 19 + [3.0])
    low, high = m["err_removed_ci"]
    assert low < 0.5 < high
    assert m["latency_ms_median"] == 1.0
    d = metrics.paired_bootstrap(good, half, "err_removed")
    assert d["diff"] == 0.5 and d["p"] < 0.01
    assert metrics.paired_bootstrap(half, half, "err_removed")["p"] == 1.0
    with pytest.raises(ValueError):
        metrics.paired_bootstrap(good, half[:5], "err_removed")
