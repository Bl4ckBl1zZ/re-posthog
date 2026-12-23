import { type MockFeature, page } from '@/testing/mock'

const FLAGS = [
  { id: 21, key: 'new-checkout' },
  { id: 22, key: 'dark-mode' },
]

export const mock: MockFeature = () => ({
  'GET /api/projects/:team/feature_flags/': ({ query }) =>
    page(FLAGS.filter(({ key }) => key.includes(query.get('search') ?? ''))),
})
