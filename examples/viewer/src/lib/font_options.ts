import type { RibbonFontOption } from '../components/office/RibbonFontSelect.js';

/**
 * Видно реальное открытое лицо, а в `w:rFonts` уходит исходное семейство:
 * по нему `@meerrec/fonts` находит файл заменителя при догрузке.
 */
export const FONT_OPTIONS: readonly RibbonFontOption[] = [
  { value: 'Calibri', label: 'Carlito' },
  { value: 'Cambria', label: 'Caladea' },
  { value: 'Times New Roman', label: 'Tinos' },
  { value: 'Arial', label: 'Arimo' },
  { value: 'Georgia', label: 'Gelasio' },
  { value: 'Consolas', label: 'Cascadia Mono' },
  { value: 'Courier New', label: 'Cousine' },
  { value: 'Comic Sans MS', label: 'Comic Neue' },
  { value: 'Impact', label: 'Anton' },
  { value: 'Arial Black', label: 'Archivo Black' },
  { value: 'Segoe UI', label: 'Selawik' },
  { value: 'Verdana', label: 'DejaVu Sans' },
  { value: 'Garamond', label: 'EB Garamond' },
  { value: 'Liberation Mono', label: 'Liberation Mono' },
  { value: 'Liberation Sans', label: 'Liberation Sans' },
  { value: 'Liberation Serif', label: 'Liberation Serif' },
  { value: 'Lucida Sans', label: 'DejaVu Sans' },
  { value: 'Microsoft YaHei', label: 'Noto Sans SC' },
  { value: 'NSimSun', label: 'Noto Serif SC' },
  { value: 'OpenSymbol', label: 'OpenSymbol' },
];
