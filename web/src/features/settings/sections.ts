import type { ProjectPath } from '@/app/nav'

interface Section {
  group: 'Project' | 'Organisation' | 'You'
  label: string
  to: ProjectPath
  keywords: string
}

/** The settings menu, in order. */
export const SECTIONS: Section[] = [
  {
    group: 'Project',
    label: 'Project settings',
    to: '/project/$teamId/settings/project',
    keywords: 'name time zone week ip cookieless cookies privacy urls environments staging delete',
  },
  {
    group: 'Project',
    label: 'Filters',
    to: '/project/$teamId/settings/filters',
    keywords: 'internal test users accounts path cleaning url regex',
  },
  {
    group: 'Project',
    label: 'Person settings',
    to: '/project/$teamId/settings/persons',
    keywords: 'people display name properties current anonymous processing',
  },
  {
    group: 'Project',
    label: 'Autocapture',
    to: '/project/$teamId/settings/autocapture',
    keywords: 'clicks web vitals performance errors exceptions dead clicks',
  },
  {
    group: 'Project',
    label: 'Recordings',
    to: '/project/$teamId/settings/recordings',
    keywords: 'session replay sample masking privacy console canvas domains triggers url event flag minimum length',
  },
  {
    group: 'Project',
    label: 'Data retention',
    to: '/project/$teamId/settings/retention',
    keywords: 'delete keep days old events recordings',
  },
  {
    group: 'Project',
    label: 'Install and token',
    to: '/project/$teamId/settings/install',
    keywords: 'sdk snippet javascript python node project api key',
  },
  {
    group: 'Project',
    label: 'Server keys',
    to: '/project/$teamId/settings/server-keys',
    keywords: 'secret feature flags local evaluation',
  },
  {
    group: 'Organisation',
    label: 'Organisation settings',
    to: '/project/$teamId/settings/organization',
    keywords: 'organization name two factor 2fa delete',
  },
  {
    group: 'Organisation',
    label: 'Members and invites',
    to: '/project/$teamId/settings/members',
    keywords: 'people team users roles invite',
  },
  {
    group: 'Organisation',
    label: 'Activity',
    to: '/project/$teamId/settings/activity',
    keywords: 'audit log history changes who',
  },
  { group: 'You', label: 'Your account', to: '/project/$teamId/settings/account', keywords: 'name password profile email address delete' },
  {
    group: 'You',
    label: 'Sign-in and sessions',
    to: '/project/$teamId/settings/security',
    keywords: 'two factor 2fa backup codes devices sign out',
  },
  {
    group: 'You',
    label: 'Personal API keys',
    to: '/project/$teamId/settings/api-keys',
    keywords: 'token rest scopes',
  },
  {
    group: 'You',
    label: 'Connected apps',
    to: '/project/$teamId/settings/connected-apps',
    keywords: 'oauth mcp assistant claude cursor codex chatgpt revoke',
  },
]
