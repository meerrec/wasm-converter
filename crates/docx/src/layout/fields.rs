//! Вычисление полей `PAGE`, `NUMPAGES` и (при `w:updateFields`) `PAGEREF` на раскладке.
//!
//! Раскладка собирает текст абзаца из run'ов (`segments` в `paragraph.rs`).
//! `PAGE` и `NUMPAGES` вычисляются по текущей странице и числу страниц прошлого
//! прохода. `PAGEREF <закладка>` по умолчанию печатает кэшированный результат
//! поля между `separate` и `end` — так поступает `LibreOffice` для документов без
//! `w:updateFields` в `settings.xml` (иначе кэш разворачивается `collect_runs`, ADR-0069).
//! Пересчёт из `bookmark_pages` (страница
//! закладки в прошлом проходе пагинации) включается только при включённом
//! `<w:updateFields w:val="true"/>`; если закладки в документе нет даже в этом
//! режиме, сохраняется кэшированный результат. Поля `REF` с переключателем номера
//! абзаца (`\n`/`\r`/`\w`/`\t`) вычисляются по метке нумерации абзаца-закладки, как в
//! `LibreOffice`, независимо от `w:updateFields` (текстовые `REF` печатают кэш).

use std::sync::Arc;

use crate::list_label::LabelMap;
use crate::model::{BlockItem, Document, Field, Inline, Paragraph, Run, RunContent};

/// Поля, которые раскладка вычисляет сама.
///
/// Прочие поля (`DATE`, текстовый `REF` без переключателя номера, `NOTEREF`…) не
/// пересчитываются — для них печатается кэшированный результат из модели.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Computed {
    /// `PAGE` — номер страницы, на которой стоит поле.
    Page,
    /// `NUMPAGES` — число страниц всего документа.
    NumPages,
    /// `PAGEREF` — номер страницы с закладкой (только при `w:updateFields`).
    PageRef,
    /// `REF` с переключателем номера абзаца (`\n`, `\r`, `\w`, `\t`) — номер цели.
    RefNumber,
}

/// Есть ли у поля `REF` переключатель ссылки на номер абзаца (точный токен `\n`/`\r`/`\w`/`\t`).
fn has_number_ref_switch(instruction: &str) -> bool {
    instruction
        .split_whitespace()
        .any(|tok| matches!(tok, "\\n" | "\\r" | "\\w" | "\\t"))
}

/// Вычисляемое поле в инструкции; `None` — поле раскладке неизвестно.
///
/// Как и `LibreOffice`, `REF` с переключателем номера абзаца (`REF _Ref… \n \n \h`)
/// вычисляется по текущей нумерации абзаца-цели даже при выключенном
/// `w:updateFields` (в кэше Word номер бывает устаревшим, а эталон печатает
/// актуальный номер). `PAGEREF` при выключенном `w:updateFields` не входит в
/// `computed` и печатает кэш (ADR-0069). Совпадение ключевого слова — по первому
/// токену, поэтому подстрока `PAGEREF` внутри аргумента не включает чужую ветку.
fn computed(instruction: &str) -> Option<Computed> {
    let keyword = instruction.split_whitespace().next()?;
    if keyword.eq_ignore_ascii_case("PAGE") {
        Some(Computed::Page)
    } else if keyword.eq_ignore_ascii_case("NUMPAGES") {
        Some(Computed::NumPages)
    } else if keyword.eq_ignore_ascii_case("PAGEREF") {
        Some(Computed::PageRef)
    } else if keyword.eq_ignore_ascii_case("REF") && has_number_ref_switch(instruction) {
        Some(Computed::RefNumber)
    } else {
        None
    }
}

/// Имя закладки — первый аргумент после ключевого слова `PAGEREF`.
fn field_bookmark_name(instruction: &str) -> Option<&str> {
    let mut tokens = instruction.split_whitespace();
    let _keyword = tokens.next()?;
    let name = tokens.next()?;
    let b = name.as_bytes();
    let (mut i, mut j) = (0, b.len());
    while i < j && b[i] == b'"' {
        i += 1;
    }
    while j > i && b[j - 1] == b'"' {
        j -= 1;
    }
    (i < j).then(|| &name[i..j])
}

/// Карта страниц закладок: отсортированный вектор `(имя, страница)` без BTree-узлов.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct BookmarkPages(Vec<(String, u32)>);

impl BookmarkPages {
    pub(crate) fn get(&self, name: &str) -> Option<u32> {
        self.0
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, page)| *page)
    }

    /// Вставить страницу при первом появлении закладки (повторы не затирают).
    pub(crate) fn insert_first(&mut self, name: &str, page: u32) {
        if self.get(name).is_none() {
            self.0.push((name.to_owned(), page));
        }
    }
}

/// Метки нумерации абзацев, на которые ссылаются закладки (`REF … \n`).
///
/// Текст берётся из `LabelMap` раскладки (единый движок нумерации), поэтому
/// ссылка на номер пункта не расходится с номером, напечатанным у самого заголовка.
#[derive(Debug, Clone, Default)]
pub(crate) struct BookmarkLabels(Vec<(String, String)>);

impl BookmarkLabels {
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, label)| label.as_str())
    }

    fn insert_first(&mut self, name: &str, label: &str) {
        if !name.is_empty() && self.get(name).is_none() {
            self.0.push((name.to_owned(), label.to_owned()));
        }
    }
}

/// Собрать карту «имя закладки → текст метки нумерации абзаца» по исходной модели.
///
/// Обход повторяет обход `list_label::compute_labels` (абзацы тела и ячеек
/// таблиц в том же порядке), чтобы метка закладки соответствовала счётчику
/// списка до пагинации. Закладки на ненумерованных абзацах не попадают в карту —
/// для них `REF` с переключателем номера сохраняет кэш.
pub(crate) fn bookmark_labels_from_model(document: &Document, labels: &LabelMap) -> BookmarkLabels {
    fn names_in(inlines: &[Inline], out: &mut Vec<String>) {
        for inline in inlines {
            match inline {
                Inline::Bookmark(bookmark) => out.push(bookmark.name.clone()),
                Inline::Hyperlink(link) => names_in(&link.runs, out),
                _ => {}
            }
        }
    }
    fn walk(
        items: &[BlockItem],
        labels: &LabelMap,
        map: &mut BookmarkLabels,
        names: &mut Vec<String>,
    ) {
        for item in items {
            match item {
                BlockItem::Paragraph(paragraph) => {
                    let label = labels.get(&paragraph.id).map(|l| l.text.as_str());
                    if let Some(label) = label.filter(|text| !text.is_empty()) {
                        names.clear();
                        names_in(&paragraph.runs, names);
                        for name in names.iter() {
                            map.insert_first(name, label);
                        }
                    }
                }
                BlockItem::Table(table) => {
                    for row in &table.rows {
                        for cell in &row.cells {
                            walk(&cell.items, labels, map, names);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut map = BookmarkLabels::default();
    walk(&document.body.items, labels, &mut map, &mut Vec::new());
    map
}

/// Что раскладка знает о полях на текущем проходе.
#[derive(Debug, Clone)]
pub(crate) struct FieldPass {
    /// Номер страницы, на которой раскладывается текущий блок.
    page: u32,
    /// Число страниц всего документа; `None` — первый проход, оно ещё не посчитано.
    num_pages: Option<u32>,
    /// Встретилось ли `NUMPAGES`: без второго прохода его нечем вычислить.
    saw_num_pages: bool,
    /// Страницы закладок прошлого прохода (`None` на первом проходе).
    bookmark_pages: Option<Arc<BookmarkPages>>,
    /// Пересчитывать ли `PAGEREF` (`w:updateFields`); `false` — печатать кэш.
    recompute_pageref: bool,
    /// Встретилось ли пересчитываемое `PAGEREF` — нужен ли проход с картой закладок.
    saw_pageref: bool,
    /// Страницы закладок, собранные движком по итогам текущего прохода.
    pub(crate) collected_bookmarks: BookmarkPages,
    /// Метки нумерации закладок-целей для `REF` с переключателем номера абзаца.
    bookmark_labels: Option<Arc<BookmarkLabels>>,
}

impl FieldPass {
    /// Проход раскладки с данными о закладках и числе страниц прошлого прохода.
    pub(crate) fn new(
        num_pages: Option<u32>,
        bookmark_pages: Option<Arc<BookmarkPages>>,
        recompute_pageref: bool,
        bookmark_labels: Option<Arc<BookmarkLabels>>,
    ) -> Self {
        Self {
            page: 1,
            num_pages,
            saw_num_pages: false,
            bookmark_pages,
            recompute_pageref,
            saw_pageref: false,
            collected_bookmarks: BookmarkPages::default(),
            bookmark_labels,
        }
    }

    /// Страница, на которой раскладывается следующий блок.
    pub(crate) fn on_page(&mut self, page: u32) {
        self.page = page;
    }

    /// Встретилось ли `NUMPAGES` — нужен ли раскладке проход с числом страниц.
    pub(crate) fn saw_num_pages(&self) -> bool {
        self.saw_num_pages
    }

    /// Встретилось ли `PAGEREF` — нужен ли проход с картой страниц закладок.
    pub(crate) fn saw_pageref(&self) -> bool {
        self.saw_pageref
    }

    /// Метки нумерации закладок-целей для `REF` номера (странице не зависят).
    pub(crate) fn bookmark_labels(&self) -> Option<&BookmarkLabels> {
        self.bookmark_labels.as_deref()
    }

    fn context(&self) -> FieldContext {
        FieldContext {
            page: self.page,
            num_pages: self.num_pages,
        }
    }
}

/// Значения полей одной подстановки.
#[derive(Debug, Clone, Copy)]
struct FieldContext {
    /// Номер страницы, на которой стоит поле.
    page: u32,
    /// Число страниц документа; `None` — ещё не известно (первый проход).
    num_pages: Option<u32>,
}

/// Подставить вычисленные значения полей в абзац.
///
/// `None` — вычисляемых полей в абзаце нет: копия абзаца не делается. При
/// выключенном `w:updateFields` поле `PAGEREF` не считается вычисляемым и
/// остаётся в модели со своим кэшированным результатом.
pub(crate) fn resolve_paragraph(paragraph: &Paragraph, pass: &mut FieldPass) -> Option<Paragraph> {
    if !has_computed(&paragraph.runs, pass.recompute_pageref) {
        return None;
    }
    let mut ctx = SubstState {
        context: pass.context(),
        bookmark_pages: pass.bookmark_pages.as_deref(),
        bookmark_labels: pass.bookmark_labels.as_deref(),
        recompute_pageref: pass.recompute_pageref,
        saw_num_pages: false,
        saw_pageref: false,
    };
    let mut resolved = paragraph.clone();
    substitute(&mut resolved.runs, &mut ctx);
    if ctx.saw_num_pages {
        pass.saw_num_pages = true;
    }
    if ctx.saw_pageref {
        pass.saw_pageref = true;
    }
    Some(resolved)
}

/// Есть ли в списке inline-элементов поле, которое раскладка вычисляет.
fn has_computed(inlines: &[Inline], recompute_pageref: bool) -> bool {
    for inline in inlines {
        let hit = match inline {
            Inline::Field(field) => match computed(&field.instruction) {
                Some(Computed::PageRef) => recompute_pageref,
                other => other.is_some(),
            },
            Inline::Hyperlink(link) => has_computed(&link.runs, recompute_pageref),
            _ => false,
        };
        if hit {
            return true;
        }
    }
    false
}

struct SubstState<'a> {
    context: FieldContext,
    bookmark_pages: Option<&'a BookmarkPages>,
    bookmark_labels: Option<&'a BookmarkLabels>,
    recompute_pageref: bool,
    saw_num_pages: bool,
    saw_pageref: bool,
}

/// Значение переключателя номера абзаца `\t` (без нецифровых знаков номера) для `REF`.
fn ref_switch_value(instruction: &str, label: &str) -> String {
    if instruction.split_whitespace().any(|tok| tok == "\\t") {
        label
            .chars()
            .filter(|ch| ch.is_ascii_digit() || *ch == '.')
            .collect()
    } else {
        label.to_owned()
    }
}

/// Подставить в `REF` с переключателем номера значение метки цели; `None`, если
/// у закладки нет метки в `BookmarkLabels` (тогда поле остаётся с кэшем).
fn ref_number_value(instruction: &str, labels: &BookmarkLabels) -> Option<String> {
    let name = field_bookmark_name(instruction)?;
    let label = labels.get(name)?;
    Some(ref_switch_value(instruction, label))
}

/// Есть ли в потоке поле `REF` номера абзаца (`RefNumber`).
fn has_ref_number(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Field(field) => computed(&field.instruction) == Some(Computed::RefNumber),
        Inline::Hyperlink(link) => has_ref_number(&link.runs),
        _ => false,
    })
}

/// Подставить в абзац ячейки таблицы только `REF` номера абзаца по меткам целей.
///
/// В отличие от [`resolve_paragraph`] не трогает `PAGE`/`NUMPAGES`/`PAGEREF` и
/// ничего не пишет в `FieldPass`: строки ячеек измеряются один раз до разрезания
/// таблицы по страницам и переиспользуются фрагментами, тогда как карта меток
/// `BookmarkLabels` постоянна на весь проход раскладки. Возвращает `None`, если
/// подстановки не было (копия модели в этом случае не делается).
pub(crate) fn resolve_cell_ref_numbers(
    paragraph: &Paragraph,
    labels: &BookmarkLabels,
) -> Option<Paragraph> {
    fn fill(inlines: &mut [Inline], labels: &BookmarkLabels) {
        for inline in inlines.iter_mut() {
            match inline {
                Inline::Hyperlink(link) => fill(&mut link.runs, labels),
                Inline::Field(field)
                    if computed(&field.instruction) == Some(Computed::RefNumber) =>
                {
                    if let Some(value) = ref_number_value(&field.instruction, labels) {
                        *inline = value_inline(field, value);
                    }
                }
                _ => {}
            }
        }
    }

    if !has_ref_number(&paragraph.runs) {
        return None;
    }
    let mut resolved = paragraph.clone();
    fill(&mut resolved.runs, labels);
    Some(resolved)
}

/// Заменить вычисленные значения полей в абзаце; прочие поля и элементы не трогаются.
fn substitute(inlines: &mut [Inline], state: &mut SubstState<'_>) {
    for inline in inlines.iter_mut() {
        match inline {
            Inline::Hyperlink(link) => substitute(&mut link.runs, state),
            Inline::Field(field) => {
                let Some(field_kind) = computed(&field.instruction) else {
                    continue;
                };
                if field_kind == Computed::RefNumber {
                    if let Some(labels) = state.bookmark_labels {
                        if let Some(value) = ref_number_value(&field.instruction, labels) {
                            *inline = value_inline(field, value);
                        }
                    }
                    // Нет закладки или метки у цели — поле остаётся в модели и
                    // разворачивается `collect_runs` в свой кэш `field.result`.
                    continue;
                }
                if field_kind == Computed::PageRef {
                    if !state.recompute_pageref {
                        continue;
                    }
                    state.saw_pageref = true;
                    if let (Some(pages), Some(name)) = (
                        state.bookmark_pages,
                        field_bookmark_name(&field.instruction),
                    ) {
                        if let Some(page) = pages.get(name) {
                            *inline = value_inline(field, page.to_string());
                        }
                    }
                    continue;
                }
                if field_kind == Computed::NumPages {
                    state.saw_num_pages = true;
                }
                *inline = value_inline(field, state.context.value(field_kind, field));
            }
            _ => {}
        }
    }
}

impl FieldContext {
    /// Значение поля `PAGE`/`NUMPAGES` (`PAGEREF` подставляется в `substitute`).
    fn value(&self, field: Computed, source: &Field) -> String {
        match field {
            Computed::Page => self.page.to_string(),
            Computed::NumPages => self
                .num_pages
                .map_or_else(|| cached_text(source), |total| total.to_string()),
            Computed::PageRef | Computed::RefNumber => cached_text(source),
        }
    }
}

/// Run со значением поля.
///
/// Форматирование берётся у первого текстового run'а кэшированного результата:
/// так номер печатается тем же кеглем и начертанием, что и результат в самом
/// документе. Результата нет (пустое поле) — значение идёт с умолчаниями
/// абзаца, как у run'а без `w:rPr`.
fn value_inline(field: &Field, value: String) -> Inline {
    let mut content = Vec::new();
    let mut first_run = None;
    let mut text_run = None;
    for inline in &field.result {
        if let Inline::Run(run) = inline {
            if first_run.is_none() {
                first_run = Some(run);
            }
            if text_run.is_none() && run.content.iter().any(|c| matches!(c, RunContent::Text(_))) {
                text_run = Some(run);
            }
        }
        if first_run.is_some() && text_run.is_some() {
            break;
        }
    }
    if let Some(run) = first_run {
        for piece in &run.content {
            if matches!(piece, RunContent::Tab) {
                content.push(RunContent::Tab);
            } else {
                break;
            }
        }
    }
    content.push(RunContent::Text(value));
    match text_run {
        Some(run) => Inline::Run(Run {
            content,
            ..run.clone()
        }),
        None => Inline::Run(Run {
            id: field.id,
            content,
            ..Run::default()
        }),
    }
}

/// Кэшированный результат поля: текст `separate`…`end`, склеенный по run'ам.
///
/// Между первым и вторым проходом он играет роль заглушки для `NUMPAGES`;
/// для `PAGE` не нужен, но стоит копейки и держит обе ветки одинаковыми.
fn cached_text(field: &Field) -> String {
    let mut text = String::new();
    for inline in &field.result {
        collect_text(inline, &mut text);
    }
    text
}

/// Текст inline-элемента; вложенные контейнеры (гиперссылка, поле) обходятся.
fn collect_text(inline: &Inline, out: &mut String) {
    match inline {
        Inline::Run(run) => {
            for content in &run.content {
                if let RunContent::Text(text) = content {
                    out.push_str(text);
                }
            }
        }
        Inline::Hyperlink(hyperlink) => {
            for inline in &hyperlink.runs {
                collect_text(inline, out);
            }
        }
        Inline::Field(field) => {
            for inline in &field.result {
                collect_text(inline, out);
            }
        }
        _ => {}
    }
}
