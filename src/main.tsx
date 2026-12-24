import React from 'react';
import ReactDOM from 'react-dom/client';

/* Bundled typefaces: Manrope for Latin chrome, IBM Plex Sans Arabic for the
   Arabic interface. Both ship with the app, so nothing is fetched at runtime. */
import '@fontsource-variable/manrope/index.css';
import '@fontsource/ibm-plex-sans-arabic/arabic-400.css';
import '@fontsource/ibm-plex-sans-arabic/arabic-500.css';
import '@fontsource/ibm-plex-sans-arabic/arabic-600.css';
import '@fontsource/ibm-plex-sans-arabic/arabic-700.css';

import App from './App';
import { ErrorBoundary } from './components/ErrorBoundary';
import { applyTheme } from './theme';
import { loadPrefs } from './prefs';
import './styles.css';

/* Paint the saved preset before React mounts, so the first frame is already
   the user's theme rather than the default one. App re-applies it on change. */
applyTheme(loadPrefs().theme);

ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary>
      <App />
    </ErrorBoundary>
  </React.StrictMode>,
);
