import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  SpeechErrorEvent,
  SpeechFinalEvent,
  SpeechListenStopRequest,
  SpeechPartialEvent,
  SpeechSpeakRequest,
  SpeechStateEvent,
} from "../../shared/contracts";

const EVENT_SPEECH_STATE = "speech:state";
const EVENT_SPEECH_ERROR = "speech:error";
const EVENT_SPEECH_PARTIAL = "speech:partial";
const EVENT_SPEECH_FINAL = "speech:final";

export async function speechAvailable(): Promise<boolean> {
  return invoke<boolean>("speech_available");
}

export async function speechListenAvailable(): Promise<boolean> {
  return invoke<boolean>("speech_listen_available");
}

export async function speechSpeak(request: SpeechSpeakRequest): Promise<void> {
  await invoke("speech_speak", { request });
}

export async function speechStop(): Promise<void> {
  await invoke("speech_stop");
}

/** Prefetch/cache the TTS engine; does not change speech UI state. */
export async function speechWarm(): Promise<void> {
  await invoke("speech_warm");
}

export async function speechListenStart(): Promise<void> {
  await invoke("speech_listen_start");
}

export async function speechListenStop(
  request: SpeechListenStopRequest = { commit: true },
): Promise<void> {
  await invoke("speech_listen_stop", { request });
}

export type SpeechEventHandlers = {
  onState?: (event: SpeechStateEvent) => void;
  onError?: (event: SpeechErrorEvent) => void;
  onPartial?: (event: SpeechPartialEvent) => void;
  onFinal?: (event: SpeechFinalEvent) => void;
};

export async function subscribeSpeechEvents(
  handlers: SpeechEventHandlers,
): Promise<UnlistenFn> {
  const unlisteners = await Promise.all([
    listen<SpeechStateEvent>(EVENT_SPEECH_STATE, (event) => {
      handlers.onState?.(event.payload);
    }),
    listen<SpeechErrorEvent>(EVENT_SPEECH_ERROR, (event) => {
      handlers.onError?.(event.payload);
    }),
    listen<SpeechPartialEvent>(EVENT_SPEECH_PARTIAL, (event) => {
      handlers.onPartial?.(event.payload);
    }),
    listen<SpeechFinalEvent>(EVENT_SPEECH_FINAL, (event) => {
      handlers.onFinal?.(event.payload);
    }),
  ]);

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
