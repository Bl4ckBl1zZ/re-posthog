// Finds the insights in the TypeScript files of a checkout of PostHog. Needs `pnpm install` in `web`:
//     node tools/stored-insights/collect.mjs <posthog> > typescript.json
// Then give the file to `collect.py`. Runs none of the files it reads, and stays out of `ee`.
import { readdirSync, readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { join, relative } from 'node:path'

const ts = createRequire(new URL('../../web/package.json', import.meta.url))('typescript')
const root = process.argv[2]
const SKIP = new Set(['ee', 'node_modules', '.git', 'dist', 'build', 'generated', 'rust', 'terraform', 'docker'])
const QUERIES = ['TrendsQuery', 'FunnelsQuery', 'RetentionQuery', 'PathsQuery', 'StickinessQuery', 'LifecycleQuery']
const INTERESTING = new RegExp(`${QUERIES.join('|')}|InsightVizNode|InsightType\\.|insight: '|DataVisualizationNode`)

function* files(folder) {
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const path = join(folder, entry.name)
    if (entry.isDirectory()) {
      if (!SKIP.has(entry.name)) yield* files(path)
    } else if (/\.(ts|tsx|mts)$/.test(entry.name) && !entry.name.endsWith('.d.ts')) yield path
  }
}

const parse = (path, text) =>
  ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true, path.endsWith('x') ? ts.ScriptKind.TSX : ts.ScriptKind.TS)

/** Values of enums by name, from the two files that have the ones of queries. */
const enums = new Map()
for (const path of ['frontend/src/types.ts', 'frontend/src/queries/schema/schema-general.ts']) {
  for (const node of parse(path, readFileSync(join(root, path), 'utf8')).statements) {
    if (!ts.isEnumDeclaration(node)) continue
    const members = new Map()
    for (const { name, initializer } of node.members) {
      if (initializer && ts.isStringLiteral(initializer)) members.set(name.text, initializer.text)
    }
    enums.set(node.name.text, members)
  }
}
const constants = new Map([
  ['RETENTION_RECURRING', 'retention_recurring'],
  ['RETENTION_FIRST_OCCURRENCE_MATCHING_FILTERS', 'retention_first_time'],
  ['RETENTION_FIRST_EVER_OCCURRENCE', 'retention_first_ever_occurrence'],
])

class Unknown extends Error {}

function valueOf(node, names) {
  if (ts.isStringLiteralLike(node)) return node.text
  if (ts.isNumericLiteral(node)) return Number(node.text)
  switch (node.kind) {
    case ts.SyntaxKind.TrueKeyword:
      return true
    case ts.SyntaxKind.FalseKeyword:
      return false
    case ts.SyntaxKind.NullKeyword:
      return null
  }
  if (ts.isAsExpression(node) || ts.isSatisfiesExpression(node) || ts.isParenthesizedExpression(node) || ts.isNonNullExpression(node)) {
    return valueOf(node.expression, names)
  }
  if (ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.MinusToken) return -valueOf(node.operand, names)
  if (ts.isArrayLiteralExpression(node)) {
    return node.elements.flatMap((item) => (ts.isSpreadElement(item) ? valueOf(item.expression, names) : [valueOf(item, names)]))
  }
  if (ts.isObjectLiteralExpression(node)) {
    const result = {}
    for (const part of node.properties) {
      if (ts.isSpreadAssignment(part)) Object.assign(result, valueOf(part.expression, names))
      else if (ts.isShorthandPropertyAssignment(part)) result[part.name.text] = valueOf(part.name, names)
      else if (ts.isPropertyAssignment(part)) {
        const key = ts.isComputedPropertyName(part.name) ? String(valueOf(part.name.expression, names)) : part.name.text
        const isUndefined = ts.isIdentifier(part.initializer) && part.initializer.text === 'undefined'
        if (!isUndefined) result[key] = valueOf(part.initializer, names)
      } else throw new Unknown()
    }
    return result
  }
  if (ts.isPropertyAccessExpression(node) && ts.isIdentifier(node.expression)) {
    const found = enums.get(node.expression.text)?.get(node.name.text)
    if (found !== undefined) return found
    if (node.expression.text === 'NodeKind') return node.name.text
  }
  if (ts.isIdentifier(node)) {
    if (constants.has(node.text)) return constants.get(node.text)
    const known = names.get(node.text)
    if (known) return valueOf(known, new Map([...names].filter(([name]) => name !== node.text)))
  }
  throw new Unknown()
}

const found = []
for (const path of files(root)) {
  const text = readFileSync(path, 'utf8')
  if (!INTERESTING.test(text)) continue
  const source = parse(path, text)
  const names = new Map()
  const learn = (node) => {
    if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.initializer) {
      // A name with two values could be either.
      names.set(node.name.text, names.has(node.name.text) ? null : node.initializer)
    }
    ts.forEachChild(node, learn)
  }
  learn(source)
  const place = relative(root, path).replaceAll('\\', '/')
  const visit = (node) => {
    if (ts.isObjectLiteralExpression(node)) {
      try {
        found.push({ place, value: valueOf(node, names) })
        return
      } catch (error) {
        if (!(error instanceof Unknown || error instanceof TypeError || error instanceof RangeError)) throw error
      }
    }
    ts.forEachChild(node, visit)
  }
  visit(source)
}
process.stdout.write(JSON.stringify(found))
