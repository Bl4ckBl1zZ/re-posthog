import { type MockFeature, page } from '@/testing/mock'

const COHORTS = [
  { id: 11, name: 'Paying customers' },
  { id: 12, name: 'Trial users' },
]

export const mock: MockFeature = () => ({
  'GET /api/projects/:team/cohorts/': ({ query }) =>
    page(COHORTS.filter(({ name }) => name.toLowerCase().includes((query.get('search') ?? '').toLowerCase()))),
})
