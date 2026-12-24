import { useQueryClient } from '@tanstack/react-query'
import { useNavigate } from '@tanstack/react-router'
import { MessageSquareCode } from 'lucide-react'
import { useState } from 'react'

import { useMutation } from '@/api/mutation'
import { useTeamId } from '@/app/session'
import { BackLink } from '@/components/back-link'
import { Button, LinkButton } from '@/components/button'
import { Field, TextArea, TextField } from '@/components/field'
import { Form } from '@/components/form'
import { Panel } from '@/components/page'
import { SceneHeader } from '@/components/scene'
import { toast } from '@/components/toast'
import { UnsavedGuard } from '@/components/unsaved-guard'

import { createPrompt } from './api'
import { NAME_HINT } from './prompt-parts'

export function NewPromptPage() {
  const teamId = useTeamId()
  const client = useQueryClient()
  const navigate = useNavigate()
  const [text, setText] = useState('')
  const [config, setConfig] = useState('')
  const create = useMutation({
    mutationFn: ({ name }: { name: string }) => {
      let parsed: unknown
      try {
        parsed = config.trim() === '' ? undefined : JSON.parse(config)
      } catch {
        throw new Error('The configuration is not valid JSON.')
      }
      return createPrompt(teamId, { name: name.trim(), prompt: text, ...(parsed !== undefined && { config: parsed }) })
    },
    onSuccess: async ({ name }) => {
      toast.success('Prompt created')
      await client.invalidateQueries({ queryKey: ['ai-prompts', teamId] })
      await navigate({ to: '/project/$teamId/ai/prompts/$name', params: { teamId, name }, ignoreBlocker: true })
    },
  })
  return (
    <>
      <SceneHeader
        name="New prompt"
        icon={<MessageSquareCode size={18} aria-hidden />}
        back={
          <BackLink to="/project/$teamId/ai/prompts" memoryKey="ai-prompts">
            Prompts
          </BackLink>
        }
      />
      <UnsavedGuard when={text !== '' && !create.isPending && !create.isSuccess} />
      <div className="max-w-4xl">
        <Panel>
          <Form<{ name: string }> onSubmit={create.mutate} error={create.error}>
            <TextField label="Name" name="name" required hint={NAME_HINT} autoComplete="off" />
            <Field label="Prompt" name="prompt" hint="Your app can fill in {{names}}. @@@prompt:name=tone|label=production@@@ puts in the prompt “tone”.">
              <TextArea required mono rows={16} value={text} onChange={(event) => setText(event.target.value)} />
            </Field>
            <Field label="Configuration" name="config" hint='Optional JSON for your app, such as {"model": "…", "temperature": 0}. No secrets.'>
              <TextArea mono rows={3} value={config} onChange={(event) => setConfig(event.target.value)} />
            </Field>
            <div className="flex gap-2">
              <Button type="submit" variant="primary" loading={create.isPending}>
                Create prompt
              </Button>
              <LinkButton to="/project/$teamId/ai/prompts" params={{ teamId }}>
                Cancel
              </LinkButton>
            </div>
          </Form>
        </Panel>
      </div>
    </>
  )
}
