import { extraFontAsset } from '@meerrec/fonts'
import type { FontFaceKind } from '@meerrec/core'
import { packageFontUrl } from './font-assets'
import { EXTRA_FACES } from './extra-fonts'

/**
 * URL шрифта для загрузчика движка: сначала дополнительный манифест
 * приложения (extra-fonts.ts), затем манифест @meerrec/fonts.
 *
 * Non-regular начертания есть не у всех семейств: если файла нет,
 * возвращаем null — движок синтезирует полужирный/курсив из regular,
 * подменять лицо чужими байтами не нужно. Carlito пропускается через
 * extraFontAsset: его regular вшит в движок.
 */
export function resolveBundledFont(family: string, face: FontFaceKind): string | null {
  const extra = EXTRA_FACES[family.toLowerCase()]?.[face]
  if (extra) return extra
  const asset = extraFontAsset(family, face)
  if (!asset) return null
  return packageFontUrl(asset.file) ?? null
}
