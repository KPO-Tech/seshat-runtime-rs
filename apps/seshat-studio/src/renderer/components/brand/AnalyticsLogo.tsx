import { useTranslation } from 'react-i18next'

type Props = { size?: number }

/** The mark of Seshat Analytics: Seshat's ring with bars and a rising line in place of the plant. One image per theme, as the main logo. */
export function AnalyticsLogo({ size = 80 }: Props) {
  const { t } = useTranslation('shell')
  const alt = t('pages.analytics.logoAlt')
  return (
    <>
      <img src="brand/analytics-mark-on-light.svg" alt={alt} width={size} height={size} className="brand-mark-on-light object-contain" />
      <img src="brand/analytics-mark-on-dark.svg" alt={alt} width={size} height={size} className="brand-mark-on-dark object-contain" />
    </>
  )
}
