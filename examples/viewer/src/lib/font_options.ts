import type { RibbonFontOption } from '../components/office/RibbonFontSelect.js';

/**
 * Гарнитуры ленты — имена семейств, которые вводит пользователь.
 *
 * Для документа байты выбирает общая гибридная политика ADR-0068: системные
 * через Local Font Access при `granted` или явном клике либо пакетные заменители
 * из `@meerrec/fonts` (Aptos в пакете нет — он остаётся в диагностике). Подпись
 * пункта в списке ленты рисуется локальным CSS `font-family` без подгрузки
 * шрифта только ради превью, а набор — распространённые гарнитуры Windows,
 * macOS и Linux плюс имена из тестовых документов. Отсутствующее у браузера
 * семейство подпись подставит своим шрифтом.
 */
export const FONT_OPTIONS: readonly RibbonFontOption[] = [
  { value: 'Calibri', label: 'Calibri' },
  { value: 'Arial', label: 'Arial' },
  { value: 'Times New Roman', label: 'Times New Roman' },
  { value: 'Cambria', label: 'Cambria' },
  { value: 'Georgia', label: 'Georgia' },
  { value: 'Verdana', label: 'Verdana' },
  { value: 'Tahoma', label: 'Tahoma' },
  { value: 'Trebuchet MS', label: 'Trebuchet MS' },
  { value: 'Segoe UI', label: 'Segoe UI' },
  { value: 'Aptos', label: 'Aptos' },
  { value: 'Courier New', label: 'Courier New' },
  { value: 'Consolas', label: 'Consolas' },
  { value: 'Garamond', label: 'Garamond' },
  { value: 'Helvetica', label: 'Helvetica' },
  { value: 'Helvetica Neue', label: 'Helvetica Neue' },
  { value: 'SF Pro', label: 'SF Pro' },
  { value: 'Menlo', label: 'Menlo' },
  { value: 'Monaco', label: 'Monaco' },
  { value: 'DejaVu Sans', label: 'DejaVu Sans' },
  { value: 'Liberation Serif', label: 'Liberation Serif' },
  { value: 'Noto Sans', label: 'Noto Sans' },
  { value: 'Noto Serif', label: 'Noto Serif' },
  { value: 'Noto Naskh Arabic', label: 'Noto Naskh Arabic' },
  { value: 'Microsoft YaHei', label: 'Microsoft YaHei' },
  { value: 'SimSun', label: 'SimSun' },
];
