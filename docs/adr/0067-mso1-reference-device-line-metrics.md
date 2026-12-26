# ADR-0067: Линейные метрики DOCX — reference device LibreOffice MSO1 (8640 DPI, `MapTwip`)

Дата: 26.12.2026
Статус: принято

## Контекст

Высота строки DOCX рассчитывалась в миллиметрах и twips через рациональные
формулы (`quantize_size_mm100`, `single_line_twips`), а PDF baseline — отдельным
округлением `hhea.ascender`. Это давало `230` twips на 10 pt Liberation Serif вместо
`231` у LibreOffice: наивное сложение метрик до округления теряет две раздельные
ступени `llround`. Анализ исходников LibreOffice 26.8.3.1
(`sw`/`vcl`, сборка `861effc5289d539f15c4c18d1ba8579ffd78728b`) показал точный
порядок операций: Writer раскладывает текст на виртуальном reference device
`RefDevMode::MSO1` с **DPI = 8640** и `MapUnit::MapTwip` (1 twip = 6 px).

Формула (`FontMetricData::ImplCalcLineSpacing`, `OutputDevice::GetTextHeight`,
`SwFntObj::GetFontHeight`):

```text
H_px   = llround(size_twips / 1440 * 8640)      # для целых twips = size_twips * 6
scale  = H_px / upem                            # целый mnHeight, не exactHeight
a_px   = round(asc_u * scale)                   # std::round — half away from zero
d_px   = round(abs(desc_u) * scale)
g_px   = round(gap_u * scale)                   # hhea lineGap → external leading
text_height_twips = llround((a_px + d_px) / 6)  # GetTextHeight, БЕЗ gap
line_gap_twips    = llround(g_px / 6)           # ExternalLeading, отдельно
height_twips      = text_height_twips + line_gap_twips
ascent_twips      = llround(a_px / 6)           # GetFontAscent, без leading
```

Ключевое свойство: `(a+d)` и `g` переводятся в twips **раздельно**; на 10 pt
`1329/6 = 221.5 → 222` и `51/6 = 8.5 → 9`, итого `231`. Все округления —
half away from zero (`llround`), не banker's rounding и не f32/floor.

Метрики `asc/desc/gap` выбираются как в `ImplCalcLineSpacing`: по умолчанию
`hhea`; `OS/2.fsSelection` бит `USE_TYPO_METRICS` (1<<7) переключает на
Typo-метрики. У Liberation Serif `fsSelection = 0x5`, бит сброшен →
`hhea 1825/-443/87`.

Проверка источником: single **37/37**, Auto 1.2 **37/37**, независимый
out-of-sample пробник **12/12** (1.0–35.5 pt) — точные совпадения
(`/tmp/lo-line-metrics-source/report.md`).

## Решение

1. В `crates/render/src/font.rs` введён общий API, чтобы не дублировать формулу
   в `docx` и `pdf`:

   ```rust
   pub struct Mso1LineMetrics {
       pub ascent_twips: i32,
       pub text_height_twips: i32,
       pub line_gap_twips: i32,
       pub height_twips: i32, // = text_height_twips + line_gap_twips
   }
   impl FontRegistry {
       pub fn mso1_line_metrics(&self, id: FontId, key: FontFaceKey, size_twips: i32) -> Mso1LineMetrics;
   }
   ```

   `size_twips = w:sz(полупункты) * 10`. Источник метрик лица —
   `skrifa::metrics::Metrics::new(Size::unscaled())`: тот же выбор по
   `fsSelection`, что и у `line_metrics_face`. Расчёт в f64 с порядком операций
   C++ (`n / fMap / dpi`), `f64::round()` = half away from zero.
2. Раскладка DOCX использует `height_twips` как single; Auto —
   целочисленно `H + trunc((p-100)*H/100)` (для `p>=100` эквивалентно
   `floor(p*H/100)`; для `p<100` `floor` недопустим). Перевод twips→px —
   делением `/15`, без обратной сетки `mm100`.
3. PDF-экспорт DOCX берёт `baseline = rect.y + mso1_line_metrics(...).ascent_twips / 20`
   (в pt). **`Tf` остаётся исходным кеглем** (CoreText получает дробный
   `mfExactHeight`, квантуется только устройство метрик), `rect.y` не
   изменяется, второго магического offset нет. Отдельные `hhea_ascent_px` /
   `snap_ascent_twips_pt` удалены.
4. Правило `Exact`/`AtLeast`, подчёркивания (1.2 pt ниже baseline, 0.6 pt) и
   операторная сетка ADR-0066 не меняются.

## Последствия

- Один источник линейных метрик для раскладки и PDF baseline; 10 pt →
  `ascent=178, text=222, gap=9, height=231` twips, Auto 1.2 → 277 twips (13.85 pt).
- На КС-11 (4-face oracle) страница 3 достигла SSIM 0.9918, страница 2 —
  0.8986; на странице 1 остался раскладочный drift межстрочного шага —
  продолжается в `crates/docx`, не в PDF.
- Границы применимости (из исходников LO): активный `w:snapToGrid`/text grid,
  `NoExternalLeading`/`fNoLeading`, первая строка абзаца (`IsParaLine`) и список
  `FontsUseWinMetrics` дают другие ветки LO и в API не моделируются; для шрифтов
  с нулевым hhea `skrifa` может выбрать Typo/Win там, где LO без `USE_TYPO`
  оставил бы hhea. Эти случаи фиксируются отдельно при появлении документов.
