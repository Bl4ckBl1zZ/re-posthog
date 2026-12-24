export interface Strength {
  /** 0 for an empty box, else 1 to 5. */
  score: number
  hint: string
}

const COMMON = [
  'password', 'passwort', 'passw0rd', 'p@ssw0rd', 'letmein', 'welcome', 'admin', 'login', 'qwerty', 'qwertz', 'azerty', 'asdf', 'iloveyou',
  'monkey', 'dragon', 'football', 'baseball', 'sunshine', 'princess', 'master', 'shadow', 'superman', 'batman', 'secret', 'changeme',
  'hello', 'hallo', 'summer', 'winter', 'trustno1', 'abc123', 'test', 'user', 'root', 'company', 'analytics',
]

const NEXT = 'Try a longer password that is no common word or pattern.'

/** Characters that follow from the one before, as in `1234`, `cba` and `aaaa`, are worth almost nothing. */
function worth(text: string): number {
  let sum = 0
  let step: number | null = null
  for (let index = 0; index < text.length; index += 1) {
    const next = index === 0 ? null : text.charCodeAt(index) - text.charCodeAt(index - 1)
    sum += next !== null && next === step && Math.abs(next) <= 1 ? 0.1 : 1
    step = next
  }
  return sum
}

/** About how many bits somebody has to guess. Rough, and rather too low than too high. */
function bits(password: string): { bits: number; reason: string } {
  let rest = password.toLowerCase()
  let known = 0
  let reason = ''
  for (const word of COMMON) {
    if (!rest.includes(word)) continue
    // A word of the list is one of a few, however long it is.
    rest = rest.replaceAll(word, '')
    known += 5
    reason = 'It has a word that many people use'
  }
  const year = /(?:19|20)\d\d/
  if (year.test(rest)) {
    rest = rest.replace(year, '')
    known += 6
    reason ||= 'Years are easy to guess'
  }
  const length = worth(rest)
  if (rest.length - length > 2) reason ||= 'Repeated characters and rows like “1234” are easy to guess'
  const kinds = [/[a-z]/, /[A-Z]/, /\d/, /[^A-Za-z\d]/].filter((kind) => kind.test(password)).length
  const each = [0, 3.1, 3.7, 4.3, 4.9][kinds] ?? 3.1
  // Digits alone have ten choices only.
  return { bits: known + length * (/^\d*$/.test(rest) ? Math.min(each, 3) : each), reason }
}

/** For a bar next to the box. The server decides what it takes. */
export function strengthOf(password: string, min: number): Strength {
  if (password === '') return { score: 0, hint: '' }
  if (password.length < min) return { score: 1, hint: `Must be at least ${min} characters long` }
  const { bits: guessed, reason } = bits(password)
  const score = guessed < 28 ? 1 : guessed < 38 ? 2 : guessed < 46 ? 3 : guessed < 58 ? 4 : 5
  return { score, hint: score >= 4 ? '' : `${reason || 'This password is too easy to guess'}. ${NEXT}` }
}
