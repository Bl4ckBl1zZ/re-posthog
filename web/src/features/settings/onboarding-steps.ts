export const ONBOARDING_STEPS = ['products', 'install', 'configure', 'invite', 'finish'] as const
export type OnboardingStep = (typeof ONBOARDING_STEPS)[number]

/** Who may not invite anybody does not see that step. */
export const stepsFor = (canInvite: boolean): OnboardingStep[] => ONBOARDING_STEPS.filter((step) => canInvite || step !== 'invite')

export const nextStep = (steps: readonly OnboardingStep[], step: OnboardingStep): OnboardingStep | undefined => steps[steps.indexOf(step) + 1]
export function previousStep(steps: readonly OnboardingStep[], step: OnboardingStep): OnboardingStep | undefined {
  const index = steps.indexOf(step)
  return index > 0 ? steps[index - 1] : undefined
}
