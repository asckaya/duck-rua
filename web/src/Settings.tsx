import { useEffect, useRef, useState } from 'react';
import { getConfig, saveConfig, speak, testModel, type ConfigPatch } from './api';
import { LOCALE_NAME, LOCALES, setLocale, useLocale, useT } from './i18n';
import { Button, Field, cn } from './ui';
import { Check, Loader2, Play, Save, X } from 'lucide-react';

type Fields = {
  base: string;
  model: string;
  key: string;
  reasoning: string;
  cameraUrl: string;
  cameraWidth: string;
  viewHost: string;
  asrBase: string;
  asrModel: string;
  asrLang: string;
  asrKey: string;
  ttsBase: string;
  ttsModel: string;
  ttsVoice: string;
  ttsFormat: string;
  ttsKey: string;
};

const BLANK: Fields = {
  base: '',
  model: '',
  key: '',
  reasoning: '',
  cameraUrl: '',
  cameraWidth: '512',
  viewHost: '',
  asrBase: '',
  asrModel: '',
  asrLang: 'zh',
  asrKey: '',
  ttsBase: '',
  ttsModel: '',
  ttsVoice: '',
  ttsFormat: 'wav',
  ttsKey: '',
};

const reason = (caught: unknown) => (caught instanceof Error ? caught.message : String(caught));

/** A place the daemon reads a key from, and whether it already has one. */
function KeySet({ set }: { set: boolean }) {
  const t = useT();
  return (
    <span
      className={cn(
        'inline-flex items-center gap-1 rounded-full border px-1.5 py-px font-mono text-[8.5px]',
        set ? 'border-reed/35 text-reed' : 'border-line text-ink-3',
      )}
    >
      <span className={cn('size-1 rounded-full', set ? 'bg-reed' : 'bg-ink-3')} />
      {set ? t('已存', 'saved') : t('没存', 'empty')}
    </span>
  );
}

function Group({ title, note, children }: { title: string; note?: string; children: React.ReactNode }) {
  return (
    <section className="flex flex-col gap-2.5 py-5 first:pt-1 last:pb-1">
      <div className="flex items-baseline gap-2">
        <h3 className="text-[11px] tracking-[0.04em] text-ink">{title}</h3>
        <span className="h-px flex-1 bg-line-soft" />
      </div>
      {note ? <p className="text-[10px] leading-relaxed text-ink-3">{note}</p> : null}
      {children}
    </section>
  );
}

export function Settings({
  open,
  onClose,
  notify,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  notify: (text: string, bad?: boolean) => void;
  onSaved: () => void;
}) {
  const t = useT();
  const active = useLocale();
  const [fields, setFields] = useState<Fields>(BLANK);
  const [keys, setKeys] = useState({ llm: false, asr: false, tts: false });
  const [path, setPath] = useState('');
  const [load, setLoad] = useState<'idle' | 'loading' | 'failed' | 'ready'>('idle');
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [trying, setTrying] = useState(false);
  const [test, setTest] = useState<{ ok: boolean; detail: string } | null>(null);
  const first = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open || load === 'loading' || load === 'ready') return;
    setLoad('loading');
    getConfig()
      .then(({ config, path }) => {
        setFields({
          base: config.llm.base,
          model: config.llm.model,
          key: '',
          reasoning: config.llm.reasoning,
          cameraUrl: config.camera.url,
          cameraWidth: String(config.camera.width),
          viewHost: config.view.host,
          asrBase: config.asr.base,
          asrModel: config.asr.model,
          asrLang: config.asr.language,
          asrKey: '',
          ttsBase: config.tts.base,
          ttsModel: config.tts.model,
          ttsVoice: config.tts.voice,
          ttsFormat: config.tts.format,
          ttsKey: '',
        });
        setKeys({ llm: config.llm.key_set, asr: config.asr.key_set, tts: config.tts.key_set });
        setPath(path);
        setLoad('ready');
        window.setTimeout(() => first.current?.focus(), 60);
      })
      .catch((caught: unknown) => {
        setLoad('failed');
        notify(t('读不到配置：{why}', 'cannot read the configuration: {why}', { why: reason(caught) }), true);
      });
  }, [open, load, notify]);

  const set = (name: keyof Fields) => (event: React.ChangeEvent<HTMLInputElement | HTMLSelectElement>) => {
    setFields((before) => ({ ...before, [name]: event.target.value }));
  };

  const trimmed = (value: string) => value.trim();

  /** A whole config in one body: the daemon writes the file, then answers with fresh status. */
  const patch = (): ConfigPatch => ({
    llm: { base: trimmed(fields.base), model: trimmed(fields.model), key: trimmed(fields.key) || null, reasoning: trimmed(fields.reasoning) },
    camera: {
      url: trimmed(fields.cameraUrl),
      width: Math.max(64, Math.min(1280, Number(fields.cameraWidth) || 512)),
    },
    view: { host: trimmed(fields.viewHost) },
    asr: {
      base: trimmed(fields.asrBase),
      model: trimmed(fields.asrModel),
      key: trimmed(fields.asrKey) || null,
      language: trimmed(fields.asrLang) || 'zh',
    },
    tts: {
      base: trimmed(fields.ttsBase),
      model: trimmed(fields.ttsModel),
      key: trimmed(fields.ttsKey) || null,
      voice: trimmed(fields.ttsVoice),
      format: trimmed(fields.ttsFormat) || 'wav',
    },
  });

  const save = async () => {
    setSaving(true);
    try {
      const { ok, status } = await saveConfig(patch());
      if (!ok) throw new Error(t('被拒绝了', 'the daemon refused it'));
      setKeys({ llm: keys.llm || !!trimmed(fields.key), asr: keys.asr || !!trimmed(fields.asrKey), tts: keys.tts || !!trimmed(fields.ttsKey) });
      setFields((before) => ({ ...before, key: '', asrKey: '', ttsKey: '' }));
      notify(t('已保存', 'saved'));
      if (status) onSaved();
      onClose();
    } catch (caught) {
      notify(t('没保存上：{why}', 'not saved: {why}', { why: reason(caught) }), true);
    } finally {
      setSaving(false);
    }
  };

  const probe = async () => {
    setTesting(true);
    setTest(null);
    try {
      const { ok, detail } = await testModel({
        base: trimmed(fields.base),
        model: trimmed(fields.model),
        key: trimmed(fields.key),
      });
      setTest({ ok, detail: detail.slice(0, 160) });
    } catch (caught) {
      setTest({ ok: false, detail: reason(caught) });
    } finally {
      setTesting(false);
    }
  };

  const tryMouth = async () => {
    setTrying(true);
    try {
      // The sample line stays Chinese on purpose: it is the voice that answers whoever walks up
      // to the duck, not a sentence this page is speaking to the person reading it.
      const out = await speak('你好，我是鸭子。');
      if (!out.ok || !out.audio) throw new Error(out.error ?? t('没有声音', 'no audio'));
      const audio = new Audio(`data:${out.audio.mime};base64,${out.audio.b64}`);
      await audio.play();
      notify(t('这是它的声音', 'this is its voice'));
    } catch (caught) {
      notify(t('没出声：{why}', 'it made no sound: {why}', { why: reason(caught) }), true);
    } finally {
      setTrying(false);
    }
  };

  const keyPlaceholder = (set: boolean) =>
    set ? t('已保存，留空不改', 'saved; leave blank to keep it') : t('粘贴 API key', 'paste the API key');

  return (
    <>
      <div
        className={cn(
          'fixed inset-0 z-40 bg-void/70 backdrop-blur-[2px] transition-opacity duration-200',
          open ? 'opacity-100' : 'pointer-events-none opacity-0',
        )}
        onClick={onClose}
        aria-hidden="true"
      />
      <div
        className={cn(
          'fixed bottom-0 right-0 z-50 flex w-[min(440px,100vw)] flex-col border-l border-line bg-panel',
          'transition-transform duration-250 ease-out',
          open ? 'translate-x-0' : 'pointer-events-none translate-x-full',
        )}
        style={{ top: 'var(--rail-h)' }}
        role="dialog"
        aria-modal="true"
        aria-label={t('设置', 'Settings')}
        inert={!open}
      >
        <div className="flex h-12 shrink-0 items-center gap-2 border-b border-line px-3">
          <span className="grid size-5 place-items-center rounded-[4px] border border-line font-ming text-[10px] text-ink-2">
            {t('设', 'S')}
          </span>
          <h2 className="text-[12px] text-ink">{t('设置', 'Settings')}</h2>
          {path && <span className="truncate font-mono text-[9px] text-ink-3">{path}</span>}
          <Button
            size="icon"
            variant="quiet"
            className="ml-auto"
            onClick={onClose}
            aria-label={t('关闭', 'Close')}
          >
            <X size={15} />
          </Button>
        </div>

        <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-3 py-3.5">
          {load === 'loading' && (
            <div className="flex items-center gap-2 py-6 text-[11px] text-ink-3">
              <Loader2 size={13} className="animate-spin" /> {t('读配置…', 'reading the configuration…')}
            </div>
          )}
          {load === 'failed' && (
            <p className="py-6 text-[11px] text-rust">
              {t(
                '读不到配置。daemon 可能没起来，或者 /api/config 被拦住了。',
                'Cannot read the configuration. The daemon may be down, or /api/config is blocked.',
              )}
            </p>
          )}

          {load === 'ready' && (
            <div className="flex flex-col divide-y divide-line-soft">
              <Group
                title={t('语言', 'Language')}
                note={t(
                  '面板跟着这个走；鸭子自己说的话不变，还是中文。',
                  'The panel follows this; the duck keeps speaking its own language.',
                )}
              >
                <div className="flex items-center gap-1.5" role="group" aria-label={t('语言', 'Language')}>
                  {LOCALES.map((code) => (
                    <button
                      key={code}
                      type="button"
                      onClick={() => setLocale(code)}
                      aria-pressed={active === code}
                      className={cn(
                        'rounded-lg border px-2.5 py-1 text-[11px] transition-colors',
                        active === code
                          ? 'border-pond/50 bg-pond/15 text-ink'
                          : 'border-line bg-raise text-ink-2 hover:text-ink',
                      )}
                    >
                      {LOCALE_NAME[code]}
                    </button>
                  ))}
                </div>
              </Group>

              <Group
                title={t('模型', 'Model')}
                note={t(
                  '这只鸭子的脑子。走 OpenAI 兼容的 /chat/completions，流式。',
                  'The brain. Speaks the OpenAI-compatible /chat/completions API, streaming.',
                )}
              >
                <Field label={t('地址', 'address')} value={fields.base} onChange={set('base')} placeholder="http://127.0.0.1:8000/v1" inputRef={first} />
                <Field label={t('模型', 'model')} value={fields.model} onChange={set('model')} placeholder="qwen2.5-vl-7b" />
                <Field
                  label="key"
                  value={fields.key}
                  onChange={set('key')}
                  placeholder={keyPlaceholder(keys.llm)}
                  type="password"
                  aside={<KeySet set={keys.llm} />}
                  hint={t(
                    '留空就是用下面这个文件里已经有的那把。',
                    'Leave it blank to keep the key already in the file below.',
                  )}
                />
                <Field
                  label={t('思考', 'reasoning')}
                  value={fields.reasoning}
                  onChange={set('reasoning')}
                  placeholder={t('服务端默认', 'server default')}
                  hint={t(
                    'off / minimal / low / medium / high / xhigh / ultra / max。写 off 就是明确不思考，留空是让服务端自己定（多数就是不动脑）。',
                    'off, minimal, low, medium, high, xhigh, ultra or max. `off` says nobody thinks; blank leaves it to the server, which usually means the same thing.',
                  )}
                />
                <div className="flex items-center gap-2">
                  <Button size="sm" variant="ghost" onClick={probe} disabled={testing || !fields.base}>
                    {testing ? <Loader2 size={11} className="animate-spin" /> : null}
                    {testing ? t('试…', 'trying…') : t('试一句', 'try a line')}
                  </Button>
                  {test && (
                    <span className={cn('min-w-0 truncate font-mono text-[9.5px]', test.ok ? 'text-reed' : 'text-rust')}>
                      {test.ok ? <Check size={9} className="mr-0.5 inline" /> : null}
                      {test.detail || (test.ok ? t('通了', 'it answered') : t('没通', 'no answer'))}
                    </span>
                  )}
                </div>
              </Group>

              <Group
                title={t('眼', 'Eyes')}
                note={t(
                  '摄像头是 daemon 去取的图，不是这个浏览器。',
                  'The camera is fetched by the daemon, not by this browser.',
                )}
              >
                <Field label={t('摄像头', 'camera')} value={fields.cameraUrl} onChange={set('cameraUrl')} placeholder="http://127.0.0.1:8080/frame" />
                <Field
                  label={t('宽度', 'width')}
                  value={fields.cameraWidth}
                  onChange={set('cameraWidth')}
                  type="number"
                  aside={<span className="font-mono text-[8.5px] text-ink-3">64–1280</span>}
                  hint={t(
                    '送给模型的图会被裁到这个宽度；原件不进上下文。',
                    'Pictures sent to the model are scaled to this width; the original never enters the context.',
                  )}
                />
                <Field label={t('仿真画面', 'sim view')} value={fields.viewHost} onChange={set('viewHost')} placeholder="127.0.0.1:7902" />
              </Group>

              <Group
                title={t('耳朵', 'Ears')}
                note={t(
                  '面板上传麦克风，daemon 转写。留空就是没有耳朵。',
                  'The panel uploads the microphone and the daemon transcribes it. Blank means no ears.',
                )}
              >
                <div className="flex items-center justify-between">
                  <span className="font-mono text-[9px] text-ink-3">{t('服务', 'service')}</span>
                  <KeySet set={keys.asr} />
                </div>
                <Field label={t('地址', 'address')} value={fields.asrBase} onChange={set('asrBase')} placeholder="http://127.0.0.1:9000/v1" />
                <Field label={t('模型', 'model')} value={fields.asrModel} onChange={set('asrModel')} placeholder="whisper-1" />
                <Field label={t('语言', 'language')} value={fields.asrLang} onChange={set('asrLang')} placeholder="zh" />
                <Field label="key" value={fields.asrKey} onChange={set('asrKey')} placeholder={keyPlaceholder(keys.asr)} type="password" />
              </Group>

              <Group
                title={t('嘴', 'Mouth')}
                note={t(
                  'daemon 合成，页面只负责把声音放出来。',
                  'The daemon synthesises; the page only plays what comes back.',
                )}
              >
                <div className="flex items-center justify-between">
                  <span className="font-mono text-[9px] text-ink-3">{t('服务', 'service')}</span>
                  <KeySet set={keys.tts} />
                </div>
                <Field label={t('地址', 'address')} value={fields.ttsBase} onChange={set('ttsBase')} placeholder="http://127.0.0.1:9880/v1" />
                <Field label={t('模型', 'model')} value={fields.ttsModel} onChange={set('ttsModel')} placeholder="tts-1" />
                <Field label={t('音色', 'voice')} value={fields.ttsVoice} onChange={set('ttsVoice')} placeholder="zh-CN-XiaoxiaoNeural" />
                <Field
                  label={t('格式', 'format')}
                  value={fields.ttsFormat}
                  onChange={set('ttsFormat')}
                  placeholder="wav"
                  hint={t('wav 或 mp3；wav 一定是流。', 'wav or mp3; wav is always streamed.')}
                />
                <Field label="key" value={fields.ttsKey} onChange={set('ttsKey')} placeholder={keyPlaceholder(keys.tts)} type="password" />
                <Button size="sm" variant="ghost" onClick={tryMouth} disabled={trying}>
                  {trying ? <Loader2 size={11} className="animate-spin" /> : <Play size={11} />}
                  {trying ? t('在合成…', 'synthesising…') : t('试一下嘴', 'try the mouth')}
                </Button>
              </Group>

              <p className="pb-2 text-[9.5px] leading-relaxed text-ink-3">
                {t(
                  'key 只写进这台机器人上的文件，不回到这个页面。改完要重启 daemon 才会换模型。',
                  'Keys are written to a file on this robot and never come back to this page. Restart the daemon to pick up a new model.',
                )}
              </p>
            </div>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2 border-t border-line px-3 py-2.5">
          <span className="min-w-0 flex-1 truncate font-mono text-[9px] text-ink-3">
            {load === 'ready' ? t('改完点保存', 'press save when you are done') : ''}
          </span>
          <Button size="sm" variant="quiet" onClick={onClose}>
            {t('取消', 'cancel')}
          </Button>
          <Button size="sm" variant="accent" onClick={save} disabled={saving || load !== 'ready'}>
            {saving ? <Loader2 size={11} className="animate-spin" /> : <Save size={11} />}
            {t('保存', 'save')}
          </Button>
        </div>
      </div>
    </>
  );
}
