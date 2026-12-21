# ADR-0063: Автоматическая загрузка шрифтов, глобальный byte cache и XLSX fonts

**Статус:** Принято
**Дата:** 03.12.2026
**Связанные ADR:** [ADR-0060](0060-runtime-font-loading.md),
[ADR-0061](0061-font-asset-package.md),
[ADR-0062](0062-on-demand-cjk-and-font-previews.md)

---

## Контекст

- ADR-0060 дал DOCX механизм `missingFonts → fetch → registerFont → relayout`,
  но демо требовало ручной команды. После editor reopen реестр создаётся заново,
  поэтому повторная загрузка обязана быть безопасной и не гоняться с новым
  документом.
- ADR-0062 оставил полные CJK по явной команде. Теперь сама команда должна
  исчезнуть из обязательного пути: документ сам называет нужные файлы, а ручная
  кнопка остаётся только повторной попыткой после ошибки.
- SimSun встречается в общих `docDefaults` и оставался видимым неуспехом даже у
  документа без китайского текста. NSimSun уже использует Noto Serif SC.
- XLSX читал `Font.name`, но мерял wrapping/`#####` и рисовал PDF шрифтом по
  умолчанию. Runtime-регистрации, per-workbook реестра и передачи байтов в PDF
  не существовало. Простое добавление пунктов в ленту изменило бы только подпись.
- Browser HTTP cache не является программным контрактом переиспользования байтов
  между вьюерами. Нужен глобальный cache, который не позволяет abort одного
  документа испортить общий ресурс остальных.

## Решение

1. **Загрузка запускается после каждого успешного open/reopen.** DOCX использует
   `openDocument`, XLSX — `show`: туда уже сходятся файл, фикстура, редактор и
   undo/redo. Поколение open увеличивается монотонно; предыдущий run получает
   abort, а его callbacks не могут изменить новое состояние. Auto и manual retry
   делят текущий Promise. Таймеров, backoff и эффектов, следящих за
   `missingFonts` и перезапускающих загрузку, нет.

2. **Ручной retry и диагностика остаются.** `#load-fonts` недоступен во время
   текущего run и при отсутствии разрешимых family. После сетевой ошибки family
   остаётся в `missingFonts`; автоматического повтора нет. Успешный open не
   обязан скрывать список неподдержанных имён — это видимый диагноз, а не сбой
   всего документа.

3. **Байты кэшируются глобально по URL.** `Map<URL, Promise<Uint8Array>>` делит
   in-flight и готовые ответы между DOCX/XLSX, всеми вьюерами и повторными open.
   Неуспешный Promise удаляется для retry. `clearFontByteCache()` — явная точка
   освобождения памяти; до неё полные CJK могут оставаться в памяти страницы.

   Abort одного вызова прекращает его ожидание и следующие регистрации, но не
   отменяет общий fetch: сигнал первого потребителя не должен обрывать остальных
   или записывать отмену как сетевой сбой. Перед `registerFont` байты
   клонируются, поэтому transfer или изменение caller'ом не портит cache.
   Регистрация family повторяется на каждый новый wasm-реестр независимо от
   кэша. SimSun и NSimSun делят URL и байты, но регистрируются под двумя именами.

4. **SimSun — второй маппинг на существующий Noto Serif SC.** Новый файл,
   preview и пункт ленты не создаются. Это стилистический заменитель с другими
   метриками (`metricCompatible: false`), а не объявление эквивалентности.

5. **XLSX получает реестр на открытую книгу.** `OpenBook` содержит workbook и
   `FontRegistry`; реестр создаётся при open, а pending fonts применяются до
   первого кадра. Семейства собираются из базовых styles и conditional DXFs с
   детерминированной case-insensitive дедупликацией. Stateless family query для
   CLI использует существующий parser, но не layout и не глобальный DOC.

6. **Семейство влияет и на измерение, и на имя в кадре.** Effective cell family
   проходит через `resolve_family` в wrapping, line metrics, alignment и numeric
   `#####`, а через `drawable_family` — в DisplayList. Регистрация очищает
   frame/layout caches в дополнение к metric caches. Режимы XLSB/ODS/ODP и
   существующие default-font wrappers не меняются.

7. **XLSX protocol повторяет DOCX без скрытого reopen.** `opened` несёт optional
   `missingFonts`; registration вызывает worker/main `FontFace`. Ответ
   `xlsx-relayouted` обновляет sheets/missing/layout/frame без `onOpened`, поэтому
   active sheet, selection и scroll не сбрасываются. PDF export получает coherent
   source/edits/font snapshot одной книги.

8. **Native XLSX PDF принимает семейства аддитивно.** Старые no-font/edit-only
   методы делегируют пустой список. `CellStyle` несёт family; измерения идут по
   resolved `FontId`, ресурсы — через `EmbeddedFonts::from_families`/`id_for`, а
   glyph subsets копятся по `(family, Face)`. Порядок `ordered_faces`, байты
   `family_bytes` и id `Session::add_font` обязаны совпадать. Fallback неизвестной
   family/face всегда ищет `DEFAULT_FONT_FAMILY`, а не первый алфавитный элемент.

9. **CLI XLSX использует ту же lazy политику, что DOCX.** Parse-only query →
   `extraFontAsset` → чтение только совпавших файлов с per-file Promise cache →
   font-capable sheet/book export. Для основного wasm добавляется lazy loader и
   package export `./pkg/*`; Node/Bun/Deno сохраняются.

## Рассмотренные варианты

- **Effect, следящий за `missingFonts`.** Отклонено: relayout меняет тот же
  список и создавал бы повторные запуски; trigger принадлежит событию open.
- **Передача AbortSignal в общий fetch.** Отклонено: отмена одного viewer могла
  бы оборвать загрузку для всех и записать её в cache как ошибку.
- **Использовать только HTTP cache.** Отклонено: он не даёт контракта общих
  байтов между вьюерами и не защищает от transfer/mutation.
- **Оставить thread-local XLSX registry.** Отклонено: семейства утекали бы между
  книгами, нарушая per-document политику ADR-0060.
- **Выполнить XLSX relayout через `opened`.** Отклонено: это сбрасывало бы
  selection/scroll после каждой регистрации.
- **Добавить только `/BaseFont` в PDF.** Недостаточно: семейство обязано влиять
  на измерение, переносы и конкретный text run, а glyph subsets разных families
  не должны смешиваться.

## Последствия

- Открытие документа с полными CJK запускает загрузку автоматически; до open
  запросов нет, а previews меню остаются отдельными маленькими файлами.
- Глобальный cache увеличивает время жизни байтов до очистки/закрытия страницы.
  Это осознанная цена переиспользования; host вызывает `clearFontByteCache()`
  на своём teardown, если память важнее повторного open.
- Уже начатая worker-регистрация не откатывается; generation guard скрывает её
  устаревший результат, а cancellation останавливает следующие регистрации.
- CLI по-прежнему делает parse для discovery и parse в экспортёре, но не второй
  layout и не читает ненужные CJK. Общий файл SimSun/NSimSun читается один раз,
  хотя регистрируются обе families.
- Не меняются charts, run-level rich text, theme cascade, conditional PDF parity
  сверх DXF discovery, shaping/per-script fallback и другие форматы.
