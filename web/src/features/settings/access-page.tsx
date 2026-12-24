import { ProjectAccessPanel } from '@/app/project-access'

import { SettingsPage } from './setting'

export function AccessControlPage() {
  return (
    <SettingsPage title="Access control">
      <div id="who-has-access" className="scroll-mt-20">
        <ProjectAccessPanel />
      </div>
    </SettingsPage>
  )
}
