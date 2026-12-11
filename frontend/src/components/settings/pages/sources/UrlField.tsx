import { DialogButton, Field, Focusable, TextField } from '@decky/ui';
import { FC, ReactNode } from 'react';

interface UrlFieldProps {
  label: string;
  icon?: ReactNode;
  button: string;
  value: string;
  disabled: boolean;
  onChange(value: string): void;
  onSubmit(): void;
}

// An address and its button in one row, under the label.
const UrlField: FC<UrlFieldProps> = ({ label, icon, button, value, disabled, onChange, onSubmit }) => (
  <Field label={label} icon={icon} childrenLayout="below" childrenContainerWidth="max">
    <Focusable flow-children="horizontal" style={{ display: 'flex', alignItems: 'center', gap: '10px', width: '100%' }}>
      <div style={{ flex: 1, minWidth: 0 }}>
        <TextField aria-label={label} value={value} onChange={(e) => onChange(e?.target.value ?? '')} />
      </div>
      <DialogButton style={{ width: '160px', minWidth: '160px' }} disabled={disabled} onClick={onSubmit}>
        {button}
      </DialogButton>
    </Focusable>
  </Field>
);

export default UrlField;
