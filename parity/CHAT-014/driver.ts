import { reserveNotificationCooldown } from '../../src/shared/notifications/notification-burst-cooldown'

export function reserveSequence(stamps: number[]): boolean[] {
  const recent = new Map<string, number>()
  return stamps.map((at) => reserveNotificationCooldown(recent, 'key', at))
}
