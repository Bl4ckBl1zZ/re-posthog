import { render, screen } from '@testing-library/react'
import { expect, test } from 'vitest'

import { Markdown } from './markdown'
import { readPicture, writePicture } from './picture'

const OWN = '/uploaded_media/0195aaaa-0000-7000-8000-000000000001'

test('a picture is stored as PostHog stores it', () => {
  const plain = { src: OWN, alt: 'Plan', layout: 'contain' as const, x: 50, y: 50 }
  expect(writePicture(plain)).toBe(`![Plan](${OWN})`)
  const cover = { ...plain, alt: 'A "plan" <x>', layout: 'cover' as const, x: 25, y: 75 }
  expect(readPicture(writePicture(cover))).toEqual(cover)
  expect(readPicture(writePicture(plain))).toEqual(plain)
})

test('text around a picture is text, and no other element is taken for one', () => {
  expect(readPicture(`Look: ![Plan](${OWN})`)).toBeNull()
  expect(readPicture('<script>alert(1)</script>')).toBeNull()
  expect(readPicture('<img src="a"><img src="b">')).toBeNull()
})

test('a picture of another server waits for a click, and one of this server is shown', () => {
  render(<Markdown text="![Logo](https://example.com/logo.png)" />)
  expect(document.querySelector('img')).toBeNull()
  expect(screen.getByRole('button', { name: 'Show picture from example.com' })).toBeTruthy()
  render(<Markdown text={`<img src="${OWN}" alt="Plan" onerror="alert(1)" />`} />)
  const image = screen.getByRole('img', { name: 'Plan' })
  expect(image.getAttribute('src')).toBe(OWN)
  expect(image.hasAttribute('onerror')).toBe(false)
})
