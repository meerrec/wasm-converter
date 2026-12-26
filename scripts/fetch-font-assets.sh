#!/usr/bin/env bash
# Сборка шрифтовых ассетов пакета `@meerrec/fonts` (ADR-0061).
#
# Движок несёт только сабсеты Carlito (`include_bytes!` в
# `crates/render/src/font.rs`). Всё остальное приходит из этого каталога: демо и
# CLI берут файл по имени семейства и регистрируют его в рантайме (ADR-0060).
#
# Гарнитуры Microsoft (Arial, Times New Roman, Georgia, Cambria, Segoe UI,
# Verdana, Garamond, Aptos) несвободны — их бинарники сюда не попадают. Вместо
# них кладутся метрически совместимые заменители: advance у них тот же, поэтому
# переносы и ширина колонок совпадают с документом, а рисунок глифа отличается.
# Регистрируются они под именем семейства из документа, так что `w:rFonts`
# находит заменитель без правок движка.
#
# Запуск: bash scripts/fetch-font-assets.sh [куда-положить]
# По умолчанию — packages/fonts/fonts.
#
# Требуется uv (https://docs.astral.sh/uv/): fonttools ставится через
# uvx --from fonttools==<версия>. Версия пришпилена — от неё зависит байтовый
# результат подрезки, а файлы лежат в репозитории.
set -euo pipefail

REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
OUT_DIR=${1:-"$REPO_ROOT/packages/fonts/fonts"}

FONTTOOLS_VERSION=4.66.1

# Набор символов — тот же, что у `scripts/subset-fonts.sh`: ASCII, Latin-1,
# кириллица, типографская пунктуация, €, №, ™. У заменителей без кириллицы
# (Gelasio, Caladea, Selawik) кодпоинтов меньше — это свойство источника, а не
# ошибка подрезки; проверка ниже печатает пропуски и не падает на них.
UNICODES="U+0020-007E"
UNICODES+=",U+00A0-00AC"
UNICODES+=",U+00AE-00FF"
UNICODES+=",U+0400-0475"
UNICODES+=",U+0477-0486"
UNICODES+=",U+0488-04FF"
UNICODES+=",U+2012-2022"
UNICODES+=",U+2026"
UNICODES+=",U+20AC"
UNICODES+=",U+2116"
UNICODES+=",U+2122"

GOOGLE_FONTS="https://raw.githubusercontent.com/google/fonts"

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$@"
  else
    shasum -a 256 "$@"  # macOS
  fi
}

command -v uvx >/dev/null 2>&1 || {
  echo "нужен uvx (uv): https://docs.astral.sh/uv/getting-started/installation/" >&2
  exit 1
}

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/src" "$TMP/subset" "$TMP/full" "$TMP/preview" "$TMP/liberation" "$OUT_DIR"

# Скачать источник и сверить контрольную сумму: `curl -f` ловит код ответа, но
# не усечённое тело, а подрезанный файл обязан воспроизводиться байт в байт.
fetch() {
  local url=$1 out=$2 want=$3
  # --speed-limit/--speed-time: raw.githubusercontent периодически «вешает»
  # соединение на несколько КБ; обрыв по низкой скорости с --retry 4 открывает
  # свежее соединение к другому краю CDN вместо минутного зависания. На байты
  # результата флаги не влияют — их гарантирует сверка sha256 ниже.
  curl -fsSL --retry 4 --connect-timeout 15 --speed-limit 10240 --speed-time 20 \
    -o "$out" "$url"
  local got
  got=$(sha256 "$out" | awk '{print $1}')
  [ "$got" = "$want" ] || {
    echo "контрольная сумма $(basename "$out") не совпала: ожидали $want, получили $got" >&2
    exit 1
  }
}

# --- Google Fonts: коммит пришпилен, файл берётся из дерева репозитория ------
#
# Один коммит на все семейства: так набор воспроизводится целиком, а не по
# частям. `ofl/tinos` не несёт OFL.txt — текст лицензии Tinos лежит в
# апстриме googlefonts/tinos, он и берётся (тоже пришпиленным коммитом).
GOOGLE_FONTS_COMMIT=3be84ecb1cb6f259e6766badc72d86fcb28f5232
TINOS_OFL_COMMIT=4106aab86ddefe26d58a69745e04ae9479d22993

# Arimo — метрический заменитель Arial: advance совпадает до единицы.
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/arimo/Arimo%5Bwght%5D.ttf" \
  "$TMP/src/Arimo.ttf" e43898b143ec826ac8cb4034816458a7047fbe0836558de2a1f8c6223ae3e0ca
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/arimo/Arimo-Italic%5Bwght%5D.ttf" \
  "$TMP/src/Arimo-Italic.ttf" a80fc54fd0233c1dfe298577c4d00f5ae81d5bb83510975e473c47e699b7f4ed
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/arimo/OFL.txt" \
  "$TMP/src/OFL-Arimo.txt" 11cce536cd2f3864d767003af5dcd739e2e15818cf2279b6175edeadd3960992

# Tinos — метрический заменитель Times New Roman.
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/tinos/Tinos-Regular.ttf" \
  "$TMP/src/Tinos-Regular.ttf" 60a0e8ef0c04dd5dd69ffe91025fa2ae5836cbd35600a82ba031977557e2cb61
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/tinos/Tinos-Bold.ttf" \
  "$TMP/src/Tinos-Bold.ttf" 393269dbab8899f938db19783eca5eac92eb431f7ae0ab45b8349ca895f1a06b
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/tinos/Tinos-Italic.ttf" \
  "$TMP/src/Tinos-Italic.ttf" 5942266ed398b155d7dc23e36833e7ec6be988f2439bdbeb8ef1bede808eaa91
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/tinos/Tinos-BoldItalic.ttf" \
  "$TMP/src/Tinos-BoldItalic.ttf" a5de79f0fe863ea0954757acb3d47b3ccd0a930ce3dd5b97230cd3866790a06e
fetch "https://raw.githubusercontent.com/googlefonts/tinos/$TINOS_OFL_COMMIT/OFL.txt" \
  "$TMP/src/OFL-Tinos.txt" cb3382d4643e8b02c12e322c220a3c76a5020d667e4fd4e7c75e744cca6caa6b

# Gelasio — метрический заменитель Georgia.
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/gelasio/Gelasio%5Bwght%5D.ttf" \
  "$TMP/src/Gelasio.ttf" 4daecea457258c9ebeb8bc99ed3fd24353618bfad3ea4b93fa0b5d0468fc04e4
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/gelasio/OFL.txt" \
  "$TMP/src/OFL-Gelasio.txt" b393cb01867c919b44381512120dc3e4c954c7b47e2035c405f3a324799a4d29

# EB Garamond — стилистический заменитель Garamond. Метрически НЕ совместим:
# открытого клона Monotype Garamond с теми же advance не существует.
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/ebgaramond/EBGaramond%5Bwght%5D.ttf" \
  "$TMP/src/EBGaramond.ttf" ef9512f92f6d579e5dc75af59a5a4b1b8b47d2eda89e00b954d44520e5369027
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/ebgaramond/OFL.txt" \
  "$TMP/src/OFL-EBGaramond.txt" 0985066662eb755ed3683ae5482a81a9195b49ce3f7e165cc2388b3dbece7dd7

# Caladea — заменитель Cambria. Заявлен метрически совместимым, но на Cambria
# 6.90i advance цифр расходится (Cambria — табличные, Caladea — пропорциональные);
# ближе открытого файла нет, см. ADR-0061.
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/caladea/Caladea-Regular.ttf" \
  "$TMP/src/Caladea-Regular.ttf" f1e899278b7b4491aba5b6a8253c4b04c050cc59b21865be5c37559a775153cd
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/caladea/OFL.txt" \
  "$TMP/src/OFL-Caladea.txt" ccdab61d371d8c8683a128a92cd7d498dbdb1d37689f7cb21f1bf6b16658d213

# --- Selawik: заменитель Segoe UI, SIL OFL 1.1, релиз 1.01 ------------------
fetch "https://github.com/microsoft/Selawik/releases/download/1.01/Selawik_Release.zip" \
  "$TMP/src/selawik.zip" 3f62c51e05e3b5a1e6241cf92a371f0be2ea1183aa87b30718bbd40832a8d423
fetch "https://raw.githubusercontent.com/microsoft/Selawik/89362e84731d1f5777fa078fd4d5ebbd339e4378/LICENSE.txt" \
  "$TMP/src/OFL-Selawik.txt" 77b7c2506d4efb22e09c8ccf10159f4956eab3ef7c007fef95de136bcf45300c
unzip -oq "$TMP/src/selawik.zip" selawk.ttf -d "$TMP/src"

# --- DejaVu Sans: заменитель Verdana, лицензия Bitstream Vera --------------
fetch "https://github.com/dejavu-fonts/dejavu-fonts/releases/download/version_2_37/dejavu-sans-ttf-2.37.zip" \
  "$TMP/src/dejavu.zip" 5c6e497a2f36552cb5ffb112c413a6af39c0f3c47653662b90b4fa6499822fd7
unzip -oq "$TMP/src/dejavu.zip" "dejavu-sans-ttf-2.37/ttf/DejaVuSans.ttf" \
  "dejavu-sans-ttf-2.37/LICENSE" -d "$TMP/src"
mv "$TMP/src/dejavu-sans-ttf-2.37/ttf/DejaVuSans.ttf" "$TMP/src/DejaVuSans.ttf"
mv "$TMP/src/dejavu-sans-ttf-2.37/LICENSE" "$TMP/src/LICENSE-DejaVu.txt"

# --- Liberation 2.1.5: полные regular, без инстанцирования и подрезки -------
# Релиз не прикладывает assets через GitHub API: официальный архив лежит по
# неизменному files/7261482 URL из описания тега 2.1.5. TTF копируются как есть.
fetch "https://github.com/liberationfonts/liberation-fonts/files/7261482/liberation-fonts-ttf-2.1.5.tar.gz" \
  "$TMP/src/liberation-fonts-ttf-2.1.5.tar.gz" 7191c669bf38899f73a2094ed00f7b800553364f90e2637010a69c0e268f25d0
tar -xzf "$TMP/src/liberation-fonts-ttf-2.1.5.tar.gz" -C "$TMP/liberation" \
  "liberation-fonts-ttf-2.1.5/LiberationMono-Regular.ttf" \
  "liberation-fonts-ttf-2.1.5/LiberationSans-Regular.ttf" \
  "liberation-fonts-ttf-2.1.5/LiberationSerif-Regular.ttf" \
  "liberation-fonts-ttf-2.1.5/LICENSE"
cp "$TMP/liberation/liberation-fonts-ttf-2.1.5/LiberationMono-Regular.ttf" \
  "$TMP/full/liberationmono-regular.ttf"
cp "$TMP/liberation/liberation-fonts-ttf-2.1.5/LiberationSans-Regular.ttf" \
  "$TMP/full/liberationsans-regular.ttf"
cp "$TMP/liberation/liberation-fonts-ttf-2.1.5/LiberationSerif-Regular.ttf" \
  "$TMP/full/liberationserif-regular.ttf"
cp "$TMP/liberation/liberation-fonts-ttf-2.1.5/LICENSE" "$TMP/src/LICENSE-Liberation.txt"

# --- Полные CJK: вариативный источник фиксируется в wght=400 ниже ------------
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/notosanssc/NotoSansSC%5Bwght%5D.ttf" \
  "$TMP/src/NotoSansSC.ttf" a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/notosanssc/OFL.txt" \
  "$TMP/src/OFL-NotoSansSC.txt" 1c05c68c34f9708415aada51f17e1b0092d2cea709bf4a94cd38114f9e73d7d9
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/notoserifsc/NotoSerifSC%5Bwght%5D.ttf" \
  "$TMP/src/NotoSerifSC.ttf" 050080d9255a86808f2945bffac582b31ef32bc36411ce29563b4961670c66f9
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/notoserifsc/OFL.txt" \
  "$TMP/src/OFL-NotoSerifSC.txt" 5e0da210fb04058a8c0087985d2d456b931c2579811a49655721d3cf0c36b6d6

# --- OpenSymbol: полный исходный TTF и оба обязательных Apache-файла ---------
OPENOFFICE_COMMIT=a1ebf20a08bfd218274014af485faa113d1aa4e1
OPENOFFICE="https://raw.githubusercontent.com/apache/openoffice/$OPENOFFICE_COMMIT/main"
fetch "$OPENOFFICE/extras/source/truetype/symbol/opens___.ttf" \
  "$TMP/src/opens___.ttf" 86f6a40ca61adfc5942fb4d2fc360ffba9abd972a7e21c1ee91e494299ff0cbc
fetch "$OPENOFFICE/LICENSE" \
  "$TMP/src/LICENSE-OpenSymbol.txt" 1aceda0a7692b28f34e25a847d5fcde556f7c26440521c9b77b9c8e695bf1c0c
fetch "$OPENOFFICE/NOTICE" \
  "$TMP/src/NOTICE-OpenSymbol.txt" 885f4669dd04b04aea3894d37fabe2c7cd6dc876744d0ca91d3b239bd1dac307
cp "$TMP/src/opens___.ttf" "$TMP/full/opensymbol-regular.ttf"

# Cousine — метрический заменитель Courier New (advance 1229/2048 ≈ 0,6 em).
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/cousine/Cousine-Regular.ttf" \
  "$TMP/src/Cousine-Regular.ttf" 1da22250675fc4c42fcf3a9736c44bc0570516105331443b663fd5cfbd1412fe
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/cousine/OFL.txt" \
  "$TMP/src/OFL-Cousine.txt" b81c4d4dc0a9f72c9155e78187316e016e2012a8102468804173dc61468b906d

# Comic Neue — стилистический заменитель Comic Sans MS (метрически не совместим).
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/comicneue/ComicNeue-Regular.ttf" \
  "$TMP/src/ComicNeue-Regular.ttf" a0ee5a37c8b27c4db0700137d928598b1e23b0089e1546a8961909176b779360
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/comicneue/OFL.txt" \
  "$TMP/src/OFL-ComicNeue.txt" 7c38a22e5878e60fe423360553e63dd7be23d29f1f60336034935dbfc96e8320

# Anton — стилистический заменитель Impact (плотный рубленый гротеск).
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/anton/Anton-Regular.ttf" \
  "$TMP/src/Anton-Regular.ttf" a4ba3a92350ebb031da0cb47630ac49eb265082ca1bc0450442f4a83ab947cab
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/anton/OFL.txt" \
  "$TMP/src/OFL-Anton.txt" ee67e6ee22790b7929f1a3769ca2801d565c64b5a9096942c1adf5596de9c9e4

# Archivo Black — заменитель Arial Black (тяжёлый гротеск).
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/archivoblack/ArchivoBlack-Regular.ttf" \
  "$TMP/src/ArchivoBlack-Regular.ttf" dd9a89a019b4849f66ab75455fe7bdf931311042cbb0f0f97acc061539703180
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/archivoblack/OFL.txt" \
  "$TMP/src/OFL-ArchivoBlack.txt" 3173acd82f8c6159b5b1037b539fcbd4edff68e65c2ea8b9412b5a5ca97b08ff

# --- Cascadia Mono: моноширинный заменитель Consolas, SIL OFL 1.1 ----------
CASCADIA_VERSION=2407.24
fetch "https://github.com/microsoft/cascadia-code/releases/download/v$CASCADIA_VERSION/CascadiaCode-$CASCADIA_VERSION.zip" \
  "$TMP/src/cascadia.zip" e67a68ee3386db63f48b9054bd196ea752bc6a4ebb4df35adce6733da50c8474
fetch "https://raw.githubusercontent.com/microsoft/cascadia-code/v$CASCADIA_VERSION/LICENSE" \
  "$TMP/src/OFL-CascadiaMono.txt" 51882cd3cdba4e16f220f44ddb08a635c38c44ea6e0975db2574f4be6f958238
unzip -oq "$TMP/src/cascadia.zip" ttf/static/CascadiaMono-Regular.ttf -d "$TMP/src"
mv "$TMP/src/ttf/static/CascadiaMono-Regular.ttf" "$TMP/src/CascadiaMono-Regular.ttf"

# --- Вариативные источники: зафиксировать wght=400 и подрезать --------------
#
# Arimo, Gelasio и EB Garamond приходят вариативными. `skrifa` читает
# вариативный файл по умолчанию (wght=400), но PDF-экспортёр встраивает
# TrueType-программу как есть, а подрезка вариативного шрифта оставляет `gvar`
# и `fvar` — лишние десятки килобайт на файл. Инстанс при 400 даёт статический
# файл с теми же advance, что у раскладки.
#
# --no-hinting: подсказки адресованы растровому хинтингу, canvas их игнорирует,
# а PDF не встраивает; на Carlito они стоили +59% размера.
# --name-IDs='*': сохраняет имена 0–14, включая copyright и текст лицензии.
uvx --from "fonttools==$FONTTOOLS_VERSION" python3 - "$TMP/src" "$TMP/subset" "$TMP/full" "$TMP/preview" "$UNICODES" <<'PY'
import pathlib
import sys

from fontTools.ttLib import TTFont
from fontTools.subset import Subsetter, parse_unicodes
from fontTools.varLib.instancer import instantiateVariableFont

src_dir, out_dir, full_dir, preview_dir, unicodes = (
    pathlib.Path(sys.argv[1]),
    pathlib.Path(sys.argv[2]),
    pathlib.Path(sys.argv[3]),
    pathlib.Path(sys.argv[4]),
    sys.argv[5],
)
expected = set(parse_unicodes(unicodes))

# (источник, имя результата, ось для фиксации или None)
JOBS = [
    ("Arimo.ttf", "arimo-regular.ttf", 400),
    ("Tinos-Regular.ttf", "tinos-regular.ttf", None),
    ("Gelasio.ttf", "gelasio-regular.ttf", 400),
    ("EBGaramond.ttf", "ebgaramond-regular.ttf", 400),
    ("Caladea-Regular.ttf", "caladea-regular.ttf", None),
    ("selawk.ttf", "selawik-regular.ttf", None),
    ("DejaVuSans.ttf", "dejavusans-regular.ttf", None),
    ("Cousine-Regular.ttf", "cousine-regular.ttf", None),
    ("ComicNeue-Regular.ttf", "comicneue-regular.ttf", None),
    ("Anton-Regular.ttf", "anton-regular.ttf", None),
    ("ArchivoBlack-Regular.ttf", "archivoblack-regular.ttf", None),
    ("CascadiaMono-Regular.ttf", "cascadiamono-regular.ttf", None),
]

# Строка, на которой меряется совместимость: те же 40 символов, что в
# `packages/fonts/test/fonts.spec.ts`. Печатается сумма advance в em — по ней
# видно, что подрезка не сдвинула метрики относительно источника.
METRIC_TEXT = "The quick brown fox jumps over the lazy dog 0123456789 WWMMii"


def advance_sum(path):
    font = TTFont(path)
    upm = font["head"].unitsPerEm
    cmap = font.getBestCmap()
    hmtx = font["hmtx"]
    return sum(hmtx[cmap[ord(ch)]][0] for ch in dict.fromkeys(METRIC_TEXT)) / upm


# Полный CJK не проходит через Subsetter: фиксируется только ось wght=400.
# Маленький файл предпросмотра содержит ровно символы ASCII-подписи в ленте.
CJK_JOBS = [
    ("NotoSansSC.ttf", "notosanssc-regular.ttf", "notosanssc-preview.ttf", "Noto Sans SC"),
    ("NotoSerifSC.ttf", "notoserifsc-regular.ttf", "notoserifsc-preview.ttf", "Noto Serif SC"),
]

for source, name, preview_name, label in CJK_JOBS:
    font = TTFont(src_dir / source)
    source_cmap = set(font.getBestCmap())
    source_glyphs = len(font.getGlyphOrder())
    font = instantiateVariableFont(font, {"wght": 400}, inplace=True)
    # Источник имеет default Thin. fontTools 4.66.1 ещё не умеет
    # updateFontNameIDs, поэтому имена статического Regular фиксируем явно.
    labels = {
        1: label,
        2: "Regular",
        4: f"{label} Regular",
        6: f"{label.replace(' ', '')}-Regular",
        16: label,
        17: "Regular",
    }
    for record in font["name"].names:
        value = labels.get(record.nameID)
        if value is not None:
            record.string = value.encode(record.getEncoding())
    if "fvar" in font or "gvar" in font:
        raise RuntimeError(f"{name}: вариативные таблицы остались после wght=400")
    if set(font.getBestCmap()) != source_cmap or len(font.getGlyphOrder()) != source_glyphs:
        raise RuntimeError(f"{name}: полный источник потерял глифы или кодпоинты")
    font.recalcTimestamp = False
    font["head"].modified = 0
    font.save(full_dir / name)

    preview = TTFont(full_dir / name)
    subsetter = Subsetter()
    subsetter.populate(text=label)
    subsetter.subset(preview)
    preview.recalcTimestamp = False
    preview["head"].modified = 0
    preview.save(preview_dir / preview_name)
    print(
        f"{name}: {source_glyphs} глифов, {len(source_cmap)} кодпоинтов, static; "
        f"{preview_name}: {(preview_dir / preview_name).stat().st_size} байт"
    )


for source, name, wght in JOBS:
    font = TTFont(src_dir / source)
    if wght is not None and "fvar" in font:
        font = instantiateVariableFont(font, {"wght": wght}, inplace=True)
    subsetter = Subsetter()
    subsetter.populate(unicodes=expected)
    subsetter.subset(font)
    # `head.modified` fontTools ставит текущим временем при сохранении — без
    # фиксации файл менялся бы при каждом прогоне, и «воспроизводится байт в
    # байт» было бы неправдой. 0 — эпоха 1904-01-01, как у детерминированных
    # генераторов фикстур.
    font.recalcTimestamp = False
    font["head"].modified = 0
    font.save(out_dir / name)
    cmap = set(TTFont(out_dir / name).getBestCmap())
    missing = sorted(expected - cmap)
    print(
        f"{name}: {len(cmap)} кодпоинтов, нет {len(missing)} из набора, "
        f"advance {advance_sum(out_dir / name):.4f} em на 40 символах"
    )


# Полные четырёхлицевые наборы метрических заменителей (ADR-0068): только
# Arimo (Arial) и Tinos (Times New Roman). Для Arimo Bold инстансируется из
# upright variable wght=700, Italic/BoldItalic — из Arimo-Italic[wght] при
# wght=400/700; Tinos берётся статическим. FontTools 4.66.1 при инстанцировании
# не обновляет имена и macStyle, поэтому фиксируем их явно — иначе Bold
# назывался бы «Arimo Regular».
# (источник, имя результата, wght или None, family, subfamily, PS-суффикс, macStyle)
FACE_JOBS = [
    ("Arimo.ttf", "arimo-bold.ttf", 700, "Arimo", "Bold", "Bold", 1),
    ("Arimo-Italic.ttf", "arimo-italic.ttf", 400, "Arimo", "Italic", "Italic", 2),
    ("Arimo-Italic.ttf", "arimo-bolditalic.ttf", 700, "Arimo", "Bold Italic", "BoldItalic", 3),
    ("Tinos-Bold.ttf", "tinos-bold.ttf", None, "Tinos", "Bold", "Bold", 1),
    ("Tinos-Italic.ttf", "tinos-italic.ttf", None, "Tinos", "Italic", "Italic", 2),
    ("Tinos-BoldItalic.ttf", "tinos-bolditalic.ttf", None, "Tinos", "Bold Italic", "BoldItalic", 3),
]

for source, name, wght, family, subfamily, ps_suffix, mac_style in FACE_JOBS:
    font = TTFont(src_dir / source)
    if wght is not None and "fvar" in font:
        font = instantiateVariableFont(font, {"wght": wght}, inplace=True)
    weight_class = 700 if mac_style & 1 else 400
    labels = {
        1: family,
        2: subfamily,
        4: f"{family} {subfamily}",
        6: f"{family}-{ps_suffix}",
        16: family,
        17: subfamily,
    }
    if family == "Arimo":
        version_id = (font["name"].getDebugName(3) or "1.341").split(";")[0]
        labels[3] = f"{version_id};GOOG;Arimo-{ps_suffix}"
    for record in font["name"].names:
        value = labels.get(record.nameID)
        if value is not None:
            record.string = value.encode(record.getEncoding())
    font["OS/2"].usWeightClass = weight_class
    font["head"].macStyle = mac_style
    fs_selection = font["OS/2"].fsSelection & ~(0x01 | 0x20 | 0x40)
    if mac_style & 1:
        fs_selection |= 0x20  # BOLD
    if mac_style & 2:
        fs_selection |= 0x01  # ITALIC
    if mac_style == 0:
        fs_selection |= 0x40  # REGULAR
    font["OS/2"].fsSelection = fs_selection

    if "fvar" in font or "gvar" in font:
        raise RuntimeError(f"{name}: вариативные таблицы остались после инстанцирования")
    subsetter = Subsetter()
    subsetter.populate(unicodes=expected)
    subsetter.subset(font)
    if "fvar" in font or "gvar" in font:
        raise RuntimeError(f"{name}: вариативные таблицы остались после подрезки")
    font.recalcTimestamp = False
    font["head"].modified = 0
    font.save(out_dir / name)
    saved = TTFont(out_dir / name)
    print(
        f"{name}: {len(saved.getBestCmap())} кодпоинтов, "
        f"family={saved['name'].getDebugName(1)}, subfamily={saved['name'].getDebugName(2)}, "
        f"advance {advance_sum(out_dir / name):.4f} em на 40 символах"
    )
PY

mkdir -p "$OUT_DIR"
cp "$TMP/subset/"*.ttf "$TMP/full/"*.ttf "$TMP/preview/"*.ttf "$OUT_DIR/"
cp "$TMP/src/OFL-"*.txt "$TMP/src/LICENSE-"*.txt "$TMP/src/NOTICE-"*.txt "$OUT_DIR/"
echo "готово: $OUT_DIR"
ls -l "$OUT_DIR"/*.ttf
