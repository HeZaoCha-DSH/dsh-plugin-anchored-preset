import { describe, expect, it } from 'vitest'
import { Config, apply } from '../../src/index.js'
import { createMockHost } from '../helpers/mock-host.js'

describe('anchored-preset HMR lifecycle', () => {
  it('cleans up restrictions, suppressions, and runtime handles across 20 reload cycles', async () => {
    const host = createMockHost()

    for (let cycle = 0; cycle < 20; cycle += 1) {
      await apply(host.ctx, Config())
      const agent = host.createAgent(`session-hmr-${cycle}`)
      host.claimMessage(agent, '帮我修复这个异常')
      expect(host.activeRestrictions.has(`session-hmr-${cycle}`)).toBe(true)
      expect(host.activeSuppressions.get(`session-hmr-${cycle}`)).toBe(1)
      expect(host.projectionCount()).toBe(1)

      host.disposePlugin()
      expect(host.activeRestrictions.size).toBe(0)
      expect(host.activeSuppressions.size).toBe(0)
      expect(host.projectionCount()).toBe(0)
    }
  })
})
