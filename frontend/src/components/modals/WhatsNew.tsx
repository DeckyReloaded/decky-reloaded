import { ConfirmModal, DialogButton, showModal } from '@decky/ui';
import { FC, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';

import { ReleaseNote, getReleaseNotes } from '../../store';
import ScrollText, { plainText } from '../ScrollText';

// What changed in a plugin, from its releases on GitHub: docs/design/whats-new.md.
interface WhatsNewProps {
  name: string;
  artifact?: string | null; // the file of the new version, when it is on GitHub
  to: string; // the version it changes to, or the installed one
  from?: string | null; // the installed version; without it only the release of `to`
}

type Notes = ReleaseNote[] | 'none' | 'failed' | undefined;

function useNotes({ name, artifact, to, from }: WhatsNewProps): Notes {
  const [notes, setNotes] = useState<Notes>();
  useEffect(() => {
    let current = true;
    getReleaseNotes(name, artifact, to, from).then(
      (found) => current && setNotes(found === null ? 'none' : found),
      (e) => {
        console.warn(`Could not get what changed in ${name}`, e);
        if (current) setNotes('failed');
      },
    );
    return () => {
      current = false;
    };
  }, [name, artifact, to, from]);
  return notes;
}

const Notes: FC<{ notes: ReleaseNote[] }> = ({ notes }) => {
  const { t } = useTranslation();
  return (
    <>
      {notes.map((note) => (
        <div key={note.version} style={{ marginBottom: '12px' }}>
          <div style={{ fontWeight: 'bold' }}>{note.title}</div>
          <pre dir="auto" style={{ ...plainText, fontFamily: 'inherit', fontSize: '0.85rem' }}>
            {note.text || t('WhatsNew.no_text')}
          </pre>
        </div>
      ))}
    </>
  );
};

function message(notes: Notes, t: (key: string) => string): string | null {
  if (notes === undefined) return t('WhatsNew.reading');
  if (notes === 'failed') return t('WhatsNew.failed');
  if (notes === 'none') return t('WhatsNew.none');
  if (notes.length === 0) return t('WhatsNew.missing');
  return null;
}

// The whole text, in its own window.
export const WhatsNewModal: FC<WhatsNewProps & { closeModal?(): void }> = ({ closeModal, ...props }) => {
  const { t } = useTranslation();
  const notes = useNotes(props);
  return (
    <ConfirmModal
      bAlertDialog
      closeModal={closeModal}
      onOK={closeModal}
      onCancel={closeModal}
      strTitle={t('WhatsNew.title', { name: props.name })}
      strOKButtonText={t('PluginFacts.close')}
    >
      {message(notes, t) ?? (
        <ScrollText>
          <Notes notes={notes as ReleaseNote[]} />
        </ScrollText>
      )}
    </ConfirmModal>
  );
};

// The beginning of it under a plugin's facts, and a button for the whole text.
const WhatsNew: FC<WhatsNewProps> = (props) => {
  const { t } = useTranslation();
  const notes = useNotes(props);
  const text = message(notes, t);
  return (
    <div style={{ marginTop: '12px' }}>
      <div style={{ fontSize: '0.8rem', textTransform: 'uppercase', opacity: 0.7 }}>{t('WhatsNew.header')}</div>
      {text === null && (
        <>
          <div style={{ maxHeight: '7.5em', overflow: 'hidden', marginTop: '4px' }}>
            <Notes notes={notes as ReleaseNote[]} />
          </div>
          {(notes as ReleaseNote[]).length > 1 ||
          (notes as ReleaseNote[])[0].text.split('\n').length > 4 ||
          (notes as ReleaseNote[])[0].text.length > 300 ? (
            <DialogButton
              style={{ marginTop: '8px', width: 'auto', minWidth: '0', padding: '4px 16px' }}
              onClick={() => showModal(<WhatsNewModal {...props} />)}
            >
              {t('WhatsNew.all')}
            </DialogButton>
          ) : null}
        </>
      )}
      {text && <div style={{ fontSize: '0.85rem', marginTop: '4px' }}>{text}</div>}
    </div>
  );
};

export default WhatsNew;
