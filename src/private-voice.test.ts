import assert from 'node:assert/strict';
import { test } from 'node:test';
import { privateVoiceSettingsOk, privateVoiceUrl } from './private-voice';
import { allowDevStack, allowLocalhost } from './trust';

test('private voice source takes only our voice-only overlay URL', () => {
  allowLocalhost(false);
  allowDevStack(false);
  assert.equal(privateVoiceUrl('https://www.trigglow.com/overlay/abc123?voice=only'), 'https://www.trigglow.com/overlay/abc123?voice=only');
  assert.equal(privateVoiceUrl('https://trigglow.com/overlay/a_b-c?voice=only'), 'https://trigglow.com/overlay/a_b-c?voice=only');
  // The normal overlay, other params, other paths, other hosts, credentials: refused.
  assert.equal(privateVoiceUrl('https://www.trigglow.com/overlay/abc123'), null);
  assert.equal(privateVoiceUrl('https://www.trigglow.com/overlay/abc123?voice=only&x=1'), null);
  assert.equal(privateVoiceUrl('https://www.trigglow.com/overlay/abc123/chat?voice=only'), null);
  assert.equal(privateVoiceUrl('https://www.trigglow.com/dock/chat?voice=only'), null);
  assert.equal(privateVoiceUrl('https://evil.example/overlay/abc123?voice=only'), null);
  assert.equal(privateVoiceUrl('https://u:p@www.trigglow.com/overlay/abc123?voice=only'), null);
  assert.equal(privateVoiceUrl('https://www.trigglow.com/overlay/abc123?voice=only#x'), null);
  assert.equal(privateVoiceUrl(42), null);
});

test('private voice settings need OBS to control the audio', () => {
  assert.equal(privateVoiceSettingsOk({ reroute_audio: true }), true);
  assert.equal(privateVoiceSettingsOk({ reroute_audio: true, shutdown: false }), true);
  assert.equal(privateVoiceSettingsOk({}), false);
  assert.equal(privateVoiceSettingsOk({ reroute_audio: true, shutdown: true }), false);
});
