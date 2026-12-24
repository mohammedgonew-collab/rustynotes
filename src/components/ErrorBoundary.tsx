import { Component } from 'react';
import type { ErrorInfo, ReactNode } from 'react';

interface Props {
  children: ReactNode;
}

interface State {
  error: Error | null;
  detail: string;
}

/**
 * The last line of defence: a crash in a render shows what happened and a way
 * back, instead of a white window with no explanation. Nothing here tries to
 * recover the broken screen; it reports and offers a reload.
 */
export class ErrorBoundary extends Component<Props, State> {
  state: State = { error: null, detail: '' };

  static getDerivedStateFromError(error: Error): Partial<State> {
    return { error };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    /* Keep the component trail: it is the only clue on a user's machine. */
    this.setState({ detail: info.componentStack ?? '' });
    if (typeof console !== 'undefined') {
      console.error('RustyNotes crashed while rendering', error, info.componentStack);
    }
  }

  render(): ReactNode {
    const { error, detail } = this.state;
    if (!error) return this.props.children;
    return (
      <div className="crash" role="alert">
        <div className="crash__card">
          <h1 className="crash__title">RustyNotes ran into a problem</h1>
          <p className="crash__body">
            The screen stopped rather than showing something wrong. Your file is
            untouched: nothing is saved until you save it.
          </p>
          <pre className="crash__detail" dir="ltr">
            {error.message || String(error)}
          </pre>
          <div className="crash__actions">
            <button
              type="button"
              className="btn btn--primary btn--sm"
              onClick={() => window.location.reload()}
            >
              Reload
            </button>
            <button
              type="button"
              className="btn btn--sm"
              onClick={() => {
                void navigator.clipboard?.writeText(
                  `${error.message}\n${error.stack ?? ''}\n${detail}`,
                );
              }}
            >
              Copy the details
            </button>
          </div>
        </div>
      </div>
    );
  }
}
