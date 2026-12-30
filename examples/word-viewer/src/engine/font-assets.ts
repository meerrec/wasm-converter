// URL-ы файлов @meerrec/fonts как ассеты Vite: эмитятся все, а скачиваются
// только те, что загрузчик запросит для недостающих семейств документа.
// Динамический `new URL` с голым specifier Vite не принимает — поэтому glob.
const fontUrls = import.meta.glob('../../node_modules/@meerrec/fonts/fonts/*.ttf', {
  query: '?url',
  import: 'default',
  eager: true,
}) as Record<string, string>

/** URL файла из каталога @meerrec/fonts; `undefined` — файла нет. */
export function packageFontUrl(file: string): string | undefined {
  return fontUrls[`../../node_modules/@meerrec/fonts/fonts/${file}`]
}
