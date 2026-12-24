import { fireEvent, screen } from '@testing-library/react'

/**
 * Chooses an entry of a menu that opened beside another one. The menu follows the way of the mouse from one to the other,
 * and here nothing has a place, so that a real pointer never arrives. The tests in the browser cover the mouse.
 */
export async function chooseInSubmenu(name: string | RegExp, role: 'menuitem' | 'menuitemradio' = 'menuitem'): Promise<void> {
  fireEvent.click(await screen.findByRole(role, { name }))
}
