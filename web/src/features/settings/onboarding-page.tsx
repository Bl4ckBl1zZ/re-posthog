import { useQuery } from '@tanstack/react-query'
import { getRouteApi, Link } from '@tanstack/react-router'
import { ArrowLeft, ArrowRight, Check } from 'lucide-react'
import { type ReactNode, useState } from 'react'

import { useCurrentProject } from '@/app/session'
import { Banner } from '@/components/banner'
import { Button, LinkButton } from '@/components/button'
import { Select } from '@/components/select'
import { ErrorState, LoadingState } from '@/components/states'
import { cx } from '@/lib/cx'

import { environmentQuery, type EnvironmentSettings } from './api'
import { SettingSwitch } from './environment-page'
import { SdkSetup } from './general-page'
import { InviteDialog } from './invite-dialog'
import { nextStep, type OnboardingStep, previousStep, stepsFor } from './onboarding-steps'
import { AddressList } from './product-pages'
import { QuickStartList } from './quick-start'
import { chosenProducts, type ProductKey, PRODUCTS } from './quick-start-tasks'
import { useEnvironmentSave } from './save'

const route = getRouteApi('/signed-in/project/$teamId/onboarding')

const TITLES: Record<OnboardingStep, string> = {
  products: 'Which products would you like to use?',
  install: 'Install',
  configure: 'Set up your configuration',
  invite: 'Invite teammates',
  finish: 'Ready to go',
}

/** The way through a new project: products, SDK, their settings, colleagues. Each step can be skipped. */
export function OnboardingPage() {
  const { team, isProjectAdmin } = useCurrentProject()
  const { step = 'products' } = route.useSearch()
  const environment = useQuery(environmentQuery(team.id))
  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col px-4 py-8">
      <title>{`${TITLES[step]} · Analytics`}</title>
      {environment.error ? (
        <ErrorState error={environment.error} onRetry={() => void environment.refetch()} />
      ) : !environment.data ? (
        <LoadingState />
      ) : isProjectAdmin ? (
        <Steps key={team.id} environment={environment.data} />
      ) : (
        <Banner>
          Only administrators can set up this project.{' '}
          <Link to="/project/$teamId/home" params={{ teamId: team.id }} className="font-medium underline underline-offset-2">
            Go to Home
          </Link>
        </Banner>
      )}
    </div>
  )
}

function Steps({ environment }: { environment: EnvironmentSettings }) {
  const { canInvite } = useCurrentProject()
  const { step = 'products' } = route.useSearch()
  const navigate = route.useNavigate()
  const { save } = useEnvironmentSave({ message: 'Your choice is saved' })
  const products = chosenProducts(environment)
  const steps = stepsFor(canInvite)
  const go = (next: OnboardingStep) => void navigate({ search: { step: next === 'products' ? undefined : next } })
  const on = nextStep(steps, step)
  const back = previousStep(steps, step)
  const frame = { title: TITLES[step], onBack: back && (() => go(back)), onNext: on && (() => go(on)) }
  switch (step) {
    case 'products':
      return (
        <ChooseProducts
          saved={environment.settings.onboarding_products === undefined ? [] : products}
          onChosen={(chosen) => {
            save.mutate({ settings: { onboarding_products: chosen } })
            go('install')
          }}
        />
      )
    case 'install':
      return (
        <Step {...frame} about="Put one of these into your app. We tell you when the first event has come." canSkip={!environment.ingested_event}>
          <SdkSetup heading="h2" />
        </Step>
      )
    case 'configure':
      return (
        <Step {...frame} about="You find all of this in the settings later." canSkip>
          <div className="flex flex-col gap-6">
            {products.map((product) => (
              <Configuration key={product} product={product} environment={environment} />
            ))}
          </div>
        </Step>
      )
    case 'invite':
      return (
        <Step {...frame} about="Analytics is more use with those who build the app with you." canSkip>
          <Invite />
        </Step>
      )
    case 'finish':
      return <Finish environment={environment} products={products} onBack={() => back && go(back)} />
  }
}

function ChooseProducts({ saved, onChosen }: { saved: ProductKey[]; onChosen: (products: ProductKey[]) => void }) {
  const { team } = useCurrentProject()
  const { save } = useEnvironmentSave({ message: 'You find all of it in the settings' })
  const [chosen, setChosen] = useState(saved)
  const [first, setFirst] = useState<ProductKey | null>(null)
  const start = first !== null && chosen.includes(first) ? first : (chosen[0] ?? null)
  return (
    <>
      <h1 className="text-center text-3xl font-bold">{TITLES.products}</h1>
      <p className="mt-2 mb-8 text-center text-muted">Select all that apply. You can use the others at any time too.</p>
      <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-4">
        {PRODUCTS.map(({ key, name, description, icon: Icon }) => {
          const isChosen = chosen.includes(key)
          return (
            <button
              key={key}
              type="button"
              aria-pressed={isChosen}
              onClick={() => setChosen(isChosen ? chosen.filter((one) => one !== key) : [...chosen, key])}
              className={cx(
                'relative flex flex-col items-center gap-2 rounded-lg border bg-surface p-4 text-center hover:border-accent',
                isChosen ? 'border-accent outline-1 outline-accent' : 'border-line',
              )}
            >
              {isChosen && <Check size={14} aria-hidden className="absolute top-2 right-2 text-accent" />}
              <Icon size={28} aria-hidden className="text-accent" />
              <span className="font-semibold">{name}</span>
              <span className="text-xs text-muted">{description}</span>
            </button>
          )
        })}
      </div>
      <div className="mt-8 flex flex-col items-center gap-4">
        <div className="flex flex-wrap items-center justify-center gap-2">
          {chosen.length > 1 && start !== null && (
            <>
              <span className="font-medium">Start with</span>
              <Select
                aria-label="Start with"
                inline
                options={PRODUCTS.filter(({ key }) => chosen.includes(key)).map(({ key, name }) => ({ value: key, label: name }))}
                value={start}
                onChange={setFirst}
              />
            </>
          )}
          <Button
            variant="primary"
            disabledReason={start === null ? 'Select at least one product to continue' : undefined}
            onClick={() => start !== null && onChosen([start, ...chosen.filter((key) => key !== start)])}
          >
            {chosen.length > 1 ? 'Go' : 'Get started'}
            <ArrowRight size={14} aria-hidden />
          </Button>
        </div>
        <Link
          to="/project/$teamId/home"
          params={{ teamId: team.id }}
          onClick={() => save.mutate({ settings: { onboarding_done: true } })}
          className="text-muted hover:text-text"
        >
          Skip setup
        </Link>
      </div>
    </>
  )
}

interface StepProps {
  title: string
  about: string
  onBack: (() => void) | undefined
  onNext: (() => void) | undefined
  canSkip?: boolean
  children: ReactNode
}

function Step({ title, about, onBack, onNext, canSkip = false, children }: StepProps) {
  return (
    <>
      <h1 className="text-2xl font-bold">{title}</h1>
      <p className="mt-1 mb-6 text-muted">{about}</p>
      {children}
      <div className="mt-8 flex flex-wrap items-center gap-2">
        <Button icon={<ArrowLeft size={14} aria-hidden />} onClick={onBack}>
          Back
        </Button>
        <span className="flex-1" />
        {canSkip && <Button onClick={onNext}>Skip for now</Button>}
        <Button variant="primary" onClick={onNext}>
          Next
          <ArrowRight size={14} aria-hidden />
        </Button>
      </div>
    </>
  )
}

function Configuration({ product, environment }: { product: ProductKey; environment: EnvironmentSettings }) {
  const { team } = useCurrentProject()
  const { settings } = environment
  const name = PRODUCTS.find(({ key }) => key === product)?.name ?? ''
  const content = {
    product_analytics: (
      <SettingSwitch
        label="Autocapture"
        hint="Records clicks, changes and page views without code for each."
        checked={settings.autocapture_opt_out !== true}
        toChange={(on) => ({ settings: { autocapture_opt_out: !on } })}
      />
    ),
    web_analytics: (
      <>
        <SettingSwitch
          label="Web vitals"
          hint="How fast your pages show up and react."
          checked={settings.autocapture_web_vitals_opt_in === true}
          toChange={(on) => ({ settings: { autocapture_web_vitals_opt_in: on } })}
        />
        <AddressList saved={environment.app_urls} disabled={false} />
      </>
    ),
    session_replay: (
      <>
        <SettingSwitch
          label="Record user sessions"
          hint="What people type is hidden unless you change it."
          checked={environment.session_recording_opt_in}
          toChange={(session_recording_opt_in) => ({ session_recording_opt_in })}
        />
        <SettingSwitch
          label="Record console logs"
          checked={settings.capture_console_log_opt_in === true}
          toChange={(on) => ({ settings: { capture_console_log_opt_in: on } })}
        />
      </>
    ),
    feature_flags: (
      <LinkButton to="/project/$teamId/settings/server-keys" params={{ teamId: team.id }}>
        Make a key for your servers
      </LinkButton>
    ),
    experiments: <p className="text-muted">Nothing to set up. Experiments use feature flags.</p>,
    surveys: (
      <SettingSwitch
        label="Enable surveys"
        checked={settings.surveys_opt_in === true}
        toChange={(on) => ({ settings: { surveys_opt_in: on } })}
      />
    ),
    error_tracking: (
      <SettingSwitch
        label="Record errors"
        hint="Those that your code does not catch."
        checked={settings.autocapture_exceptions_opt_in === true}
        toChange={(on) => ({ settings: { autocapture_exceptions_opt_in: on } })}
      />
    ),
    logs: <p className="text-muted">Send them with OpenTelemetry. The page of the logs has the address.</p>,
  } satisfies Record<ProductKey, ReactNode>
  return (
    <section aria-label={name}>
      <h2 className="mb-2 font-semibold">{name}</h2>
      <div className="flex flex-col items-start gap-2">{content[product]}</div>
    </section>
  )
}

function Invite() {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button variant="primary" onClick={() => setOpen(true)}>
        Invite team members
      </Button>
      {open && <InviteDialog onClose={() => setOpen(false)} />}
    </>
  )
}

function Finish({ environment, products, onBack }: { environment: EnvironmentSettings; products: ProductKey[]; onBack: () => void }) {
  const { team } = useCurrentProject()
  const { save } = useEnvironmentSave({ message: 'Your project is set up' })
  const finish = () => save.mutate({ settings: { onboarding_done: true } })
  return (
    <>
      <h1 className="text-2xl font-bold">{TITLES.finish}</h1>
      <p className="mt-1 mb-6 text-muted">This is what is left to try. You find the list again at “Quick start”.</p>
      <div className="flex flex-col gap-6">
        {products.map((product) => (
          <section key={product} aria-label={PRODUCTS.find(({ key }) => key === product)?.name} className="rounded-md border border-line bg-surface p-3">
            <h2 className="mb-1 px-2 font-semibold">{PRODUCTS.find(({ key }) => key === product)?.name}</h2>
            <QuickStartList environment={environment} product={product} onOpen={finish} />
          </section>
        ))}
      </div>
      <div className="mt-8 flex items-center justify-between gap-2">
        <Button icon={<ArrowLeft size={14} aria-hidden />} onClick={onBack}>
          Back
        </Button>
        <LinkButton variant="primary" to="/project/$teamId/home" params={{ teamId: team.id }} onClick={finish}>
          Finish
        </LinkButton>
      </div>
    </>
  )
}
