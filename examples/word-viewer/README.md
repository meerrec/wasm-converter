# Docx Reader (example-word-viewer)

Демо-просмотрщик документов .docx в браузере в духе Word Online на
**собственном движке doc-converter** (`@meerrec/core`, Rust/WASM): разбор
OOXML и раскладка страниц — в Rust, кадр рисуется на canvas в Web Worker.
Файл открывается локально — на сервер ничего не отправляется.

## Запуск (из корня монорепозитория)

```bash
pnpm install
pnpm build:wasm                                  # обязательно: wasm-пакеты
pnpm -F @meerrec/example-word-viewer dev         # разработка
pnpm -F @meerrec/example-word-viewer build       # сборка в dist/
pnpm -F @meerrec/example-word-viewer preview     # предпросмотр dist/
```

Тулчейн выровнен с `examples/viewer` (Vite 5, @vitejs/plugin-react 5);
зависимости движка — `workspace:*` на `packages/core`, `packages/wasm`,
`packages/wasm-docx`, `packages/fonts`.

## Возможности

- открытие .docx кнопкой «Открыть» или перетаскиванием в окно;
- раскладка движка: переносы строк, поля и размеры страниц, разрывы,
  таблицы с границами/заливкой, изображения, стили текста;
- оглавление по заголовкам документа (уровни из `headingLevel` текстового
  слоя), клик переходит к разделу; на мобильном — выдвижная панель;
- поиск по текстовому слою (`getFullTextLayer`): подсветка совпадений
  полупрозрачными прямоугольниками поверх canvas (bbox run'ов), навигация
  «prev/next», Esc — сброс;
- масштаб 50–200 %, клик по процентам возвращает 100 %;
- автоподгон ширины страниц на узких экранах;
- счётчик «страница / всего»;
- **шрифты**: недостающие семейства документа автоматически подгружаются
  (через `loadFontsForDocument` с одной перераскладкой в конце) из двух
  источников — манифест `@meerrec/fonts` (22 семейства: Carlito/Calibri,
  Arimo/Arial, Tinos/Times New Roman, Caladea/Cambria, Gelasio/Georgia,
  Selawik/Segoe UI, Verdana, ComicNeue/Comic Sans, Anton/Impact,
  Liberation, Noto, OpenSymbol и др.) и дополнительный манифест приложения
  `src/engine/extra-fonts.ts` (+24 семейства): скачанные открытые шрифты
  PT Sans Narrow (Arial Narrow), STIX Two Math (Cambria Math),
  Noto Sans Symbols, Noto Sans Bengali (Vrinda) — файлы и OFL-лицензии в
  `public/fonts-extra/`; плюс алиасы на файлы пакета (Tahoma, Trebuchet MS,
  New York, Palatino Linotype, Book Antiqua, Century Gothic/Schoolbook,
  Franklin Gothic, Corbel, Candara, Constantia, Helvetica/Helvetica Neue,
  Calibri Light, Aptos, GPN_DIN и др.). Семейства без заменителя
  (Wingdings) честно показываются значком «Замена шрифтов» внизу;
- при старте открывается встроенный демо-документ (`public/demo.docx`).

## Технологии

- React 19 + TypeScript + Vite, Tailwind CSS, компоненты shadcn/ui, иконки lucide-react;
- рендер — `createDocxViewer` из `@meerrec/core`; воркер собирается Vite
  (`src/engine/docx_worker.ts?worker&url`), wasm-модули отдаются URL-ами
  и грузятся лениво (`src/engine/urls.ts`);
- поиск и оглавление построены на TextLayer движка — отдельного DOM-документа нет.

## Структура

```
src/engine/          воркер, URL-ы wasm-модулей, резолвер и манифесты шрифтов
src/lib/document.ts  стопка страниц, оглавление из TextLayer
src/components/      EngineCanvas (вьюер + оверлей), Toolbar, Sidebar
src/pages/Home.tsx   состояние: открытие, поиск, зум, пейджер
public/demo.docx     демо-документ
public/fonts-extra/  дополнительные OFL-шрифты и их лицензии
```

## Ограничения

- подсветка поиска — по прямоугольнику всего run'а, а не точных символов;
- только .docx (не .doc, не зашифрованные файлы);
- возможности раскладки — по возможностям движка doc-converter
  (сноски/комментарии в раскладку не попадают, нет обтекания плавающих рисунков).
