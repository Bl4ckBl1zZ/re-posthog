/** What is wrong with the address of a webhook, or `undefined`. */
export function addressProblem(address: string): string | undefined {
  const text = address.trim()
  return /^https?:\/\/[^\s/]+/i.test(text) && URL.canParse(text) ? undefined : 'The address must start with https:// or http://.'
}

/** All that is shown of it later, as the rest is a secret. */
export const hostOf = (address: string) => (URL.canParse(address) ? new URL(address).origin : address)
