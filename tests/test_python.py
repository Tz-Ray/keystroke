"""The Python package, with a small model that the tests build themselves."""

import hashlib
import io
import json
import os
import subprocess
import sys
import threading

import pytest

keystroke = pytest.importorskip("keystroke")
from keystroke import Corrector, cli, models  # noqa: E402

ENGLISH = {
    "the": 5000, "a": 2000, "i": 2000, "is": 1500, "this": 900, "main": 90,
    "character": 60, "characters": 40, "charter": 20, "chapter": 50, "cat": 60,
    "hello": 80, "world": 90, "people": 200, "were": 400, "where": 300,
    "London": 40, "test": 50,
}  # fmt: skip
RUSSIAN = {"привет": 100, "мир": 100, "как": 200, "дела": 90}


@pytest.fixture()
def model_dir(tmp_path, monkeypatch):
    """Models for English and Russian, and no others."""
    d = tmp_path / "models"
    d.mkdir()
    (d / "en.ksm").write_bytes(keystroke.model_from_counts("en", ENGLISH))
    (d / "ru.ksm").write_bytes(keystroke.model_from_counts("ru", RUSSIAN))
    monkeypatch.setenv("KEYSTROKE_MODELS", str(d))
    # A checkout may have real models in ./models.
    monkeypatch.chdir(tmp_path)
    monkeypatch.setattr(models, "cache_dir", lambda: tmp_path / "cache")
    monkeypatch.delenv("KEYSTROKE_MODEL_URL", raising=False)
    return d


@pytest.fixture(scope="module")
def english():
    return Corrector.from_counts(ENGLISH)


def test_corrects_with_context(english):
    r = english.correct("the main vhatixyrt")
    assert r.text == str(r) == "the main character"
    assert [(c.start, c.end, c.before, c.after) for c in r.changes] == [
        (9, 18, "vhatixyrt", "character")
    ]
    assert (r.lang, r.layout, r.reading.kind) == ("en", "us", "direct")
    assert r.typing in ("careful", "hasty", "by ear", "sloppy", "wild")
    assert r.cost < r.literal_cost


def test_positions_are_string_indices(english):
    text = "«😀» tje cat; hrllo"
    r = english.correct(text)
    assert [c.after for c in r.changes] == ["the", "hello"]
    for c in r.changes:
        assert text[c.start : c.end] == c.before


def test_good_text_is_left_alone(english):
    for text in ["", "  ", "the cat is this.", "a@b.cd 42"]:
        r = english.correct(text)
        assert r.text == text
        assert r.changes == []


def test_suggest(english):
    found = english.suggest("vhatixyrt", left="the main", count=3)
    assert found[0].text == "character"
    assert len(found) <= 3
    chances = [s.probability for s in found]
    assert chances == sorted(chances, reverse=True)
    assert 0 < sum(chances) <= 1.001
    assert english.suggest("cat", count=0) == []


def test_the_word_that_correct_chose_tops_its_suggestions(english):
    text = "this is the main vhatixyrt"
    r = english.correct(text)
    (change,) = r.changes
    left = text[: change.start]
    found = english.suggest(change.before, left=left, typing=r.typing)
    assert found[0].text == change.after == "character"


def test_words_in_another_script_stay(english):
    assert english.correct("привет, tje cat").text == "привет, the cat"


def test_usual_capitals_come_back(english):
    assert english.suggest("Lpndon", count=1)[0].text == "London"


def test_correct_many_is_the_same_as_one_by_one(english):
    texts = ["the main vhatixyrt", "hrllo worls", "", "tje cat"] * 25
    expected = [english.correct(t) for t in texts]
    for threads in (0, 1, 3):
        assert english.correct_many(texts, threads=threads) == expected
    assert english.correct_many([]) == []
    with pytest.raises(TypeError):
        english.correct_many("text")


def test_shared_between_threads(english):
    results = []
    work = [
        threading.Thread(target=lambda: results.append(english.correct("hrllo worls").text))
        for _ in range(8)
    ]
    for t in work:
        t.start()
    for t in work:
        t.join()
    assert results == ["hello world"] * 8


def test_wrong_layout(model_dir):
    c = Corrector("en", also=["ru"])
    assert c.also == [("ru", "ru")]
    r = c.correct("ghbdtn vbh")
    assert (r.text, r.lang, r.layout) == ("привет мир", "ru", "ru")
    assert (r.reading.kind, r.reading.active) == ("wrong_layout", "us")
    assert [(c.start, c.end, c.after) for c in r.changes] == [(0, 6, "привет"), (7, 10, "мир")]


def test_shifted_hands(english):
    r = english.correct("yjod od s yrdy")
    assert r.text == "this is a test"
    assert (r.reading.kind, r.reading.hand, r.reading.columns) == ("shifted_hands", "both", 1)
    assert str(r.reading) == "both hands 1 key too far right"
    assert len(r.changes) == 4


def test_layouts():
    assert keystroke.languages()["en"][0] == "us"
    assert keystroke.layouts()["de"] == "German (QWERTZ)"
    words = {"zeit": 100, "weit": 100}
    assert Corrector.from_counts(words, "de").suggest("teit", count=1)[0].text == "zeit"
    with pytest.raises(ValueError, match="unknown layout 'nope'"):
        Corrector.from_counts(words, "de", layout="nope")
    with pytest.raises(ValueError, match="no usual layout"):
        Corrector.from_counts(words, "xx")
    assert Corrector.from_counts(words, "xx", layout="us").layout == "us"


def test_options(model_dir):
    defaults = keystroke.default_options()
    assert defaults["params"]["regimes"][0]["name"] == "careful"
    stubborn = Corrector("en", options={"caution": 100.0, "params": {"level": 3}})
    assert stubborn.correct("hrllo").text == "hrllo"
    assert Corrector("en", options=defaults).correct("hrllo").text == "hello"
    with pytest.raises(ValueError, match="unknown option 'params.levle'"):
        Corrector("en", options={"params": {"levle": 3}})
    with pytest.raises(ValueError):
        Corrector("en", options={"caution": "much"})


def test_own_words():
    typed = "hello Zhanna, the wrold is Zhamna"
    before = Corrector.from_counts(ENGLISH).correct(typed).text
    assert "Zhanna" not in before.replace("hello Zhanna", "")
    c = Corrector.from_counts(ENGLISH, words=["Zhanna", "kubectl"])
    assert c.correct(typed).text == "hello Zhanna, the world is Zhanna"
    assert c.correct("this is kubectk").text == "this is kubectl"
    with pytest.raises(ValueError, match="not a single word"):
        Corrector.from_counts(ENGLISH, words=["two words"])
    with pytest.raises(TypeError):
        Corrector.from_counts(ENGLISH, words="word")


def test_bad_counts():
    for counts in ({}, {"a": 0}, {"a": float("nan")}, {"": 1}):
        with pytest.raises(ValueError):
            keystroke.model_from_counts("en", counts)


def test_missing_model(model_dir, monkeypatch):
    monkeypatch.setattr(models, "published", lambda: {"de": {"sha256": "0", "size": 1}})
    with pytest.raises(keystroke.ModelNotFound, match="keystroke download de") as e:
        Corrector("de")
    assert str(model_dir) in str(e.value)
    with pytest.raises(FileNotFoundError, match="no published model"):
        Corrector("fr")
    with pytest.raises(ValueError):
        Corrector("../en", layout="us")


def test_damaged_model(model_dir):
    path = model_dir / "en.ksm"
    path.write_bytes(path.read_bytes()[:-20])
    with pytest.raises(ValueError, match="model"):
        Corrector("en")


def test_download(model_dir, tmp_path, monkeypatch):
    data = (model_dir / "ru.ksm").read_bytes()
    listing = {"ru": {"sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}}
    monkeypatch.setattr(models, "published", lambda: listing)
    monkeypatch.setenv("KEYSTROKE_MODEL_URL", model_dir.as_uri())
    seen = []
    path = keystroke.download("ru", progress=lambda done, total: seen.append((done, total)))
    assert path == tmp_path / "cache" / "ru.ksm"
    assert path.read_bytes() == data
    assert seen[-1] == (len(data), len(data))
    # What is there and right is not fetched again.
    (model_dir / "ru.ksm").unlink()
    assert keystroke.download("ru") == path
    assert keystroke.find_model("ru") == path


def test_download_that_breaks_off(model_dir, monkeypatch):
    class Reply(io.BytesIO):
        headers = {"Content-Length": "1000"}

    monkeypatch.setenv("KEYSTROKE_MODEL_URL", "https://example.org")
    monkeypatch.setattr(models.urllib.request, "urlopen", lambda *_, **__: Reply(b"x" * 500))
    with pytest.raises(ConnectionError, match="500 of 1000"):
        keystroke.download("xx")


def test_download_refuses_the_wrong_file(model_dir, tmp_path, monkeypatch):
    monkeypatch.setattr(models, "published", lambda: {"ru": {"sha256": "0" * 64, "size": 1}})
    monkeypatch.setenv("KEYSTROKE_MODEL_URL", model_dir.as_uri())
    with pytest.raises(ValueError, match="Nothing was installed"):
        keystroke.download("ru")
    assert list((tmp_path / "cache").iterdir()) == []
    monkeypatch.setenv("KEYSTROKE_MODEL_URL", (tmp_path / "nowhere").as_uri())
    with pytest.raises(ConnectionError):
        keystroke.download("ru")
    monkeypatch.delenv("KEYSTROKE_MODEL_URL")
    with pytest.raises(ValueError, match="no model is published for 'xx'"):
        keystroke.download("xx")


def test_command_line(model_dir, monkeypatch, capsys):
    assert cli.main(["fix", "the", "main", "vhatixyrt"]) == 0
    assert capsys.readouterr().out == "the main character\n"
    assert cli.main(["fix", "--also", "ru:ru", "ghbdtn"]) == 0
    assert capsys.readouterr().out == "привет\n"
    assert cli.main(["suggest", "vhatixyrt", "--left", "the main", "--count", "2"]) == 0
    assert "%  character" in capsys.readouterr().out.splitlines()[0]
    assert cli.main(["languages"]) == 0
    rows = [line.split() for line in capsys.readouterr().out.splitlines()]
    assert ["ru", "installed", "ru"] in rows
    assert cli.main(["layouts"]) == 0
    assert "German (QWERTZ)" in capsys.readouterr().out
    assert cli.main(["fix", "--lang", "de", "x"]) == 1
    assert "error: no model for language 'de'" in capsys.readouterr().err


def test_command_line_notices(model_dir, capsys):
    assert cli.main(["notices"]) == 0
    assert capsys.readouterr().out.startswith("en ru\n")


def test_command_line_own_words(model_dir, tmp_path, capsys):
    own = tmp_path / "words.txt"
    own.write_text("Zhanna\n\nkubectl\n", "utf-8")
    assert cli.main(["fix", "--words", str(own), "this is kubectk"]) == 0
    assert capsys.readouterr().out == "this is kubectl\n"


def test_command_line_reads_lines(model_dir):
    env = {**os.environ, "PYTHONIOENCODING": "utf-8"}
    done = subprocess.run(
        [sys.executable, "-m", "keystroke", "fix"],
        input=b"hrllo worls\r\n\ntje cat",
        stdout=subprocess.PIPE,
        env=env,
        check=True,
    )
    assert done.stdout == b"hello world\r\n\nthe cat"


def test_model_list_tool(model_dir, tmp_path):
    tool = os.path.join(os.path.dirname(__file__), "..", "tools", "list_models.py")
    out = tmp_path / "list.json"
    subprocess.run([sys.executable, tool, str(model_dir), "--out", str(out)], check=True)
    listing = json.loads(out.read_text())["models"]
    data = (model_dir / "en.ksm").read_bytes()
    assert listing["en"] == {"sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}
    assert sorted(listing) == ["en", "ru"]
