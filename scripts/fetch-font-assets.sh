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
mkdir -p "$TMP/src" "$TMP/subset" "$OUT_DIR"

# Скачать источник и сверить контрольную сумму: `curl -f` ловит код ответа, но
# не усечённое тело, а подрезанный файл обязан воспроизводиться байт в байт.
fetch() {
  local url=$1 out=$2 want=$3
  curl -fsSL --retry 3 -o "$out" "$url"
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
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/arimo/OFL.txt" \
  "$TMP/src/OFL-Arimo.txt" 11cce536cd2f3864d767003af5dcd739e2e15818cf2279b6175edeadd3960992

# Tinos — метрический заменитель Times New Roman.
fetch "$GOOGLE_FONTS/$GOOGLE_FONTS_COMMIT/ofl/tinos/Tinos-Regular.ttf" \
  "$TMP/src/Tinos-Regular.ttf" 60a0e8ef0c04dd5dd69ffe91025fa2ae5836cbd35600a82ba031977557e2cb61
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
uvx --from "fonttools==$FONTTOOLS_VERSION" python3 - "$TMP/src" "$TMP/subset" "$UNICODES" <<'PY'
import pathlib
import sys

from fontTools.ttLib import TTFont
from fontTools.subset import Subsetter, parse_unicodes
from fontTools.varLib.instancer import instantiateVariableFont

src_dir, out_dir, unicodes = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3]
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
PY

mkdir -p "$OUT_DIR"
cp "$TMP/subset/"*.ttf "$OUT_DIR/"
cp "$TMP/src/OFL-"*.txt "$TMP/src/LICENSE-DejaVu.txt" "$OUT_DIR/"
echo "готово: $OUT_DIR"
ls -l "$OUT_DIR"/*.ttf
