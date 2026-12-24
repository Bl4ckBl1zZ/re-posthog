export const PLACES_CREDIT = { href: 'https://db-ip.com', text: 'IP Geolocation by DB-IP' }

/** The licence of the built-in places of addresses asks for this link where they are shown. See NOTICE. */
export function PlacesCredit() {
  return (
    <a href={PLACES_CREDIT.href} target="_blank" rel="noopener noreferrer" className="underline">
      {PLACES_CREDIT.text}
    </a>
  )
}
