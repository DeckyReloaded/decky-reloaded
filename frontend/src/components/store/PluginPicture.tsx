import { FC, useState } from 'react';

import { SourcePlugin } from '../../store';

// Most lists have no pictures: the first letter then, in a color of its own.
const PluginPicture: FC<{ plugin: SourcePlugin }> = ({ plugin }) => {
  const [failed, setFailed] = useState(false);
  const hue = [...plugin.name].reduce((sum, letter) => (sum * 31 + letter.codePointAt(0)!) % 360, 0);
  const box = { width: '96px', height: '60px', borderRadius: '4px', flexShrink: 0 };
  return (
    <div className="deckyStoreCardImageContainer" style={box}>
      {plugin.image_url && !failed ? (
        <img
          className="deckyStoreCardImage"
          loading="lazy"
          src={plugin.image_url}
          onError={() => setFailed(true)}
          style={{ ...box, objectFit: 'cover' }}
        />
      ) : (
        <div
          aria-hidden
          style={{
            ...box,
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            fontSize: '1.6em',
            background: `hsl(${hue}, 30%, 28%)`,
          }}
        >
          {[...plugin.name.trim()][0]?.toUpperCase()}
        </div>
      )}
    </div>
  );
};

export default PluginPicture;
