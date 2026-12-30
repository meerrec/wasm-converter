import type { FontFaceKind } from '@meerrec/core'
import { packageFontUrl } from './font-assets'

/**
 * Дополнительные гарнитуры поверх манифеста @meerrec/fonts.
 *
 * Два источника:
 * - `public/fonts-extra/` — скачанные открытые шрифты (OFL, лицензии рядом):
 *   PT Sans Narrow (Arial Narrow), STIX Two Math (Cambria Math),
 *   Noto Sans Symbols, Noto Sans Bengali (Vrinda);
 * - алиасы на файлы пакета: у части семейств открытого клона нет,
 *   поэтому подставляем ближайший по рисунку из имеющихся (это честная
 *   стилистическая замена, не metric-compatible клон).
 */
type Faces = Partial<Record<FontFaceKind, string>>

const extra = (file: string): string => `${import.meta.env.BASE_URL}fonts-extra/${file}`
const pkg = (file: string): string => packageFontUrl(file) ?? ''

const ARIMO: Faces = {
  regular: pkg('arimo-regular.ttf'),
  bold: pkg('arimo-bold.ttf'),
  italic: pkg('arimo-italic.ttf'),
  'bold-italic': pkg('arimo-bolditalic.ttf'),
}
const TINOS: Faces = {
  regular: pkg('tinos-regular.ttf'),
  bold: pkg('tinos-bold.ttf'),
  italic: pkg('tinos-italic.ttf'),
  'bold-italic': pkg('tinos-bolditalic.ttf'),
}
const DEJAVU: Faces = { regular: pkg('dejavusans-regular.ttf') }
const CALADEA: Faces = { regular: pkg('caladea-regular.ttf') }
const CARLITO: Faces = { regular: pkg('carlito-subset.ttf') }
const NARROW: Faces = {
  regular: extra('pt-sans-narrow-regular.ttf'),
  bold: extra('pt-sans-narrow-bold.ttf'),
}

/** Ключи — имена семейств из `w:rFonts` в нижнем регистре. */
export const EXTRA_FACES: Record<string, Faces> = {
  // Открытые заменители, скачанные в public/fonts-extra.
  'arial narrow': NARROW,
  'aptos narrow': NARROW,
  'cambria math': { regular: extra('stix-two-math-regular.ttf') },
  'noto sans symbols': { regular: extra('noto-sans-symbols.ttf') },
  vrinda: { regular: extra('noto-sans-bengali.ttf') },

  // Алиасы на файлы @meerrec/fonts.
  tahoma: DEJAVU,
  'trebuchet ms': DEJAVU,
  'arial unicode ms': DEJAVU,
  'new york': TINOS,
  'palatino linotype': TINOS,
  'book antiqua': TINOS,
  'century schoolbook': TINOS,
  'century gothic': ARIMO,
  'franklin gothic': ARIMO,
  'franklin gothic medium': ARIMO,
  corbel: ARIMO,
  candara: ARIMO,
  helvetica: ARIMO,
  'helvetica neue': ARIMO,
  gpn_din: ARIMO,
  'gpn_din regular': ARIMO,
  constantia: CALADEA,
  // Aptos открытого клона не имеет: движок и так рисует его Carlito —
  // регистрация лишь делает замену явной. Calibri Light — тот же рисунок.
  aptos: CARLITO,
  'aptos display': CARLITO,
  'calibri light': CARLITO,
}
