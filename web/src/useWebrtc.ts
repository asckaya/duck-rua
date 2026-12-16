import { useEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';

export type WebrtcStatus = 'idle' | 'connecting' | 'live' | 'failed';

export type WebrtcSize = { w: number; h: number };

const SIGNAL_PORT = 8443;
const CONNECT_TIMEOUT = 8000;
const DEFAULT_ROTATION = 90;

function normalizeRotation(value: unknown): number | null {
  const n = Number(value);
  if (!Number.isFinite(n)) return null;
  return (((Math.round(n / 90) * 90) % 360) + 360) % 360;
}

function rewriteCandidate(candidate: string, clientIp: string | null): string | null {
  if (!candidate.includes('.local')) return candidate;
  if (!clientIp || !/^\d+\.\d+\.\d+\.\d+$/.test(clientIp)) return null;
  return candidate.replace(/ ([A-Za-z0-9._-]+\.local) /g, ` ${clientIp} `);
}

function applyVideoInfo(info: unknown): { width?: number; height?: number; rotation?: number } {
  if (!info || typeof info !== 'object') return {};
  const record = info as Record<string, unknown>;
  const result: { width?: number; height?: number; rotation?: number } = {};
  const rotation = normalizeRotation(record.rotate);
  if (rotation !== null) result.rotation = rotation;
  const width = Number(record.width);
  const height = Number(record.height);
  if (Number.isFinite(width) && Number.isFinite(height) && width > 0 && height > 0) {
    result.width = width;
    result.height = height;
  }
  return result;
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' ? (value as Record<string, unknown>) : null;
}

export function useWebrtc(
  videoRef: RefObject<HTMLVideoElement | null>,
  enabled: boolean,
  onFail: () => void,
) {
  const [status, setStatus] = useState<WebrtcStatus>('idle');
  const [note, setNote] = useState<string | null>(null);
  const [rotation, setRotation] = useState(DEFAULT_ROTATION);
  const [sourceSize, setSourceSize] = useState<{ width: number; height: number } | null>(null);
  const [visible, setVisible] = useState(() => !document.hidden);
  const failRef = useRef(onFail);
  failRef.current = onFail;

  useEffect(() => {
    const onVisibility = () => setVisible(!document.hidden);
    document.addEventListener('visibilitychange', onVisibility);
    return () => document.removeEventListener('visibilitychange', onVisibility);
  }, []);

  useEffect(() => {
    if (!enabled || !visible) {
      setStatus('idle');
      setNote(null);
      return;
    }

    let alive = true;
    let failed = false;
    let live = false;
    let ws: WebSocket | null = null;
    let pc: RTCPeerConnection | null = null;
    let sessionId: string | number | null = null;
    let starting = false;
    let clientIp: string | null = null;
    let timeoutTimer = 0;
    let disconnectTimer = 0;
    let queue = Promise.resolve();

    const measure = () => {
      if (!alive) return;
      const video = videoRef.current;
      if (!video || video.videoWidth <= 0 || video.videoHeight <= 0) return;
      setSourceSize((before) => {
        if (before && before.width === video.videoWidth && before.height === video.videoHeight) return before;
        return { width: video.videoWidth, height: video.videoHeight };
      });
    };

    const markLive = () => {
      if (!alive || failed || live) return;
      const video = videoRef.current;
      if (!video || video.videoWidth <= 0 || video.videoHeight <= 0) return;
      live = true;
      window.clearTimeout(timeoutTimer);
      timeoutTimer = 0;
      setStatus('live');
      setNote(null);
      measure();
    };

    const onVideoEvent = () => {
      measure();
      markLive();
    };

    const video = videoRef.current;
    video?.addEventListener('loadedmetadata', onVideoEvent);
    video?.addEventListener('loadeddata', onVideoEvent);
    video?.addEventListener('playing', onVideoEvent);
    video?.addEventListener('resize', onVideoEvent);

    const send = (message: unknown) => {
      if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(message));
    };

    const stopSession = (signalMedias: boolean) => {
      window.clearTimeout(timeoutTimer);
      timeoutTimer = 0;
      window.clearTimeout(disconnectTimer);
      disconnectTimer = 0;
      if (signalMedias && ws && ws.readyState === WebSocket.OPEN && sessionId !== null) {
        try {
          ws.send(JSON.stringify({ type: 'endSession', sessionId }));
        } catch {
          // The socket is already going away.
        }
      }
      if (pc) {
        try {
          pc.getSenders().forEach((sender) => sender.track?.stop());
          pc.getReceivers().forEach((receiver) => receiver.track?.stop());
          pc.close();
        } catch {
          // A malformed peer connection should not block cleanup.
        }
      }
      pc = null;
      sessionId = null;
      starting = false;
      if (ws) {
        ws.onopen = null;
        ws.onmessage = null;
        ws.onerror = null;
        ws.onclose = null;
        try {
          ws.close();
        } catch {
          // The socket is already closed.
        }
      }
      ws = null;
      const element = videoRef.current;
      if (element) {
        const stream = element.srcObject;
        if (stream instanceof MediaStream) {
          stream.getTracks().forEach((track) => {
            try {
              track.stop();
            } catch {
              // The track is already ended.
            }
          });
        }
        element.srcObject = null;
      }
    };

    const fail = (reason: string) => {
      if (!alive || failed) return;
      failed = true;
      stopSession(true);
      alive = false;
      setStatus('failed');
      setNote(reason);
      failRef.current();
    };

    const createPeer = () => {
      const peer = new RTCPeerConnection({ iceServers: [] });
      pc = peer;

      peer.ontrack = (event) => {
        const element = videoRef.current;
        if (!element) return;
        const stream = event.streams[0] ?? new MediaStream([event.track]);
        element.srcObject = stream;
        element.muted = true;
        element.playsInline = true;
        const mark = () => {
          measure();
          markLive();
        };
        event.track.onunmute = mark;
        event.track.onmute = () => {
          if (alive && !failed) setNote('视频轨暂无数据');
        };
        event.track.onended = () => {
          if (alive && !failed) fail('视频轨已结束');
        };
        void element.play().catch(() => {});
        mark();
      };

      peer.onicecandidate = (event) => {
        if (!alive || sessionId === null || !event.candidate) return;
        const candidate = rewriteCandidate(event.candidate.candidate, clientIp);
        if (candidate === null) return;
        send({
          type: 'peer',
          sessionId,
          ice: {
            candidate,
            sdpMLineIndex: event.candidate.sdpMLineIndex,
          },
        });
      };

      peer.onconnectionstatechange = () => {
        if (!alive || failed) return;
        if (peer.connectionState === 'failed') {
          fail('WebRTC 连接失败');
        } else if (peer.connectionState === 'disconnected') {
          if (!disconnectTimer) {
            disconnectTimer = window.setTimeout(() => {
              disconnectTimer = 0;
              if (alive && !failed && peer.connectionState === 'disconnected') fail('WebRTC 连接中断');
            }, 2500);
          }
        } else if (peer.connectionState === 'connected') {
          window.clearTimeout(disconnectTimer);
          disconnectTimer = 0;
          if (videoRef.current && videoRef.current.videoWidth > 0) markLive();
        } else if (peer.connectionState === 'closed') {
          fail('WebRTC 连接已关闭');
        }
      };

      peer.ondatachannel = (event) => {
        const control = event.channel;
        control.onopen = () => {
          if (!alive || failed) return;
          try {
            control.send(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'media.video', params: {} }));
          } catch {
            // The control channel may close immediately; the video can still play.
          }
        };
        control.onmessage = (message) => {
          if (!alive || failed) return;
          let body: unknown;
          try {
            body = JSON.parse(String(message.data));
          } catch {
            return;
          }
          const record = asRecord(body);
          if (!record) return;
          let info: unknown;
          if (record.method === 'media.video') {
            info = record.params;
          } else if (record.id === 1) {
            info = record.result;
          }
          const parsed = applyVideoInfo(info);
          if (parsed.rotation !== undefined) setRotation(parsed.rotation);
          if (parsed.width !== undefined && parsed.height !== undefined) {
            setSourceSize({ width: parsed.width, height: parsed.height });
          }
        };
      };
    };

    const handleMessage = async (raw: string) => {
      if (!alive || failed) return;
      let parsed: unknown;
      try {
        parsed = JSON.parse(raw);
      } catch {
        return;
      }
      const message = asRecord(parsed);
      if (!message) return;
      switch (message.type) {
        case 'welcome':
          send({ type: 'list' });
          break;
        case 'list': {
          if (sessionId !== null || starting) break;
          const producers = Array.isArray(message.producers) ? message.producers : [];
          const producer = producers.map(asRecord).find((item): item is Record<string, unknown> => item !== null);
          const id = producer?.id;
          if ((typeof id !== 'string' && typeof id !== 'number') || !producer) {
            fail('没有可用的摄像头流');
            return;
          }
          starting = true;
          send({ type: 'startSession', peerId: id });
          break;
        }
        case 'sessionStarted': {
          starting = false;
          const id = message.sessionId;
          if (typeof id !== 'string' && typeof id !== 'number') {
            fail('信令没有返回会话编号');
            return;
          }
          sessionId = id;
          createPeer();
          break;
        }
        case 'peer': {
          const peer = pc;
          if (!peer) break;
          const sdp = asRecord(message.sdp);
          if (sdp && sdp.type === 'offer' && typeof sdp.sdp === 'string') {
            await peer.setRemoteDescription({ type: 'offer', sdp: sdp.sdp });
            const answer = await peer.createAnswer();
            await peer.setLocalDescription(answer);
            send({ type: 'peer', sessionId, sdp: { type: 'answer', sdp: answer.sdp } });
            break;
          }
          const ice = asRecord(message.ice);
          if (ice && typeof ice.candidate === 'string') {
            try {
              await peer.addIceCandidate({
                candidate: ice.candidate,
                sdpMLineIndex: typeof ice.sdpMLineIndex === 'number' ? ice.sdpMLineIndex : null,
              });
            } catch {
              // A single unusable candidate should not kill a session that other candidates can finish.
            }
          }
          break;
        }
        case 'endSession': {
          const reason = typeof message.reason === 'string' && message.reason.trim() ? message.reason : '';
          fail(reason ? `视频会话已结束：${reason}` : '视频会话已结束');
          break;
        }
        case 'sessionRejected': {
          const reason = typeof message.reason === 'string' ? message.reason : '机器人拒绝了视频会话';
          fail(`视频会话被拒绝：${reason}`);
          break;
        }
        case 'error':
          fail(String(message.details ?? 'WebRTC 信令错误'));
          break;
        default:
          break;
      }
    };

    const start = async () => {
      setStatus('connecting');
      setNote(null);
      setRotation(DEFAULT_ROTATION);
      setSourceSize(null);
      timeoutTimer = window.setTimeout(() => {
        if (alive && !live) fail('视频流连接超时');
      }, CONNECT_TIMEOUT);

      if (window.location.protocol === 'https:') {
        fail('HTTPS 页面无法直连 WebRTC 信令');
        return;
      }

      try {
        const response = await fetch('/api/peer', { cache: 'no-store' });
        if (response.ok) {
          const body = asRecord(await response.json());
          if (typeof body?.addr === 'string') clientIp = body.addr;
        }
      } catch {
        // Without the browser's LAN address we can still try; .local candidates will be dropped.
      }
      if (!alive) return;

      const host = window.location.hostname;
      if (!host) {
        fail('没有可用的机器人地址');
        return;
      }

      try {
        ws = new WebSocket(`ws://${host}:${SIGNAL_PORT}`);
      } catch {
        fail('无法创建 WebRTC 信令连接');
        return;
      }

      ws.onopen = () => {
        if (!alive) return;
        setStatus('connecting');
      };
      ws.onerror = () => fail('WebRTC 信令连接失败');
      ws.onclose = () => {
        if (!alive || failed) return;
        fail('WebRTC 信令连接已断开');
      };
      ws.onmessage = (event) => {
        queue = queue
          .then(() => handleMessage(String(event.data)))
          .catch((error: unknown) => fail(error instanceof Error ? error.message : String(error)));
      };
    };

    void start();

    return () => {
      alive = false;
      stopSession(true);
      video?.removeEventListener('loadedmetadata', onVideoEvent);
      video?.removeEventListener('loadeddata', onVideoEvent);
      video?.removeEventListener('playing', onVideoEvent);
      video?.removeEventListener('resize', onVideoEvent);
    };
  }, [enabled, visible, videoRef]);

  const quarter = rotation === 90 || rotation === 270;
  const size: WebrtcSize | null = sourceSize
    ? quarter
      ? { w: sourceSize.height, h: sourceSize.width }
      : { w: sourceSize.width, h: sourceSize.height }
    : null;

  return { status, note, rotation, size };
}
