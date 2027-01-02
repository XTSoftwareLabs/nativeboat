import { createContext, useCallback, useContext, useEffect, useMemo, useReducer, useRef, useState } from 'react';
import type { ChangeEvent, FormEvent, ReactNode } from 'react';

type Currency = 'USD' | 'EUR' | 'JPY';

interface Item {
  id: number;
  name: string;
  price: number;
  quantity: number;
  tags: readonly string[];
}

type Action =
  | { type: 'add'; item: Item }
  | { type: 'remove'; id: number }
  | { type: 'quantity'; id: number; quantity: number }
  | { type: 'clear' };

interface State {
  items: Item[];
  history: Action['type'][];
}

const rates: Record<Currency, number> = { USD: 1, EUR: 0.92, JPY: 151.4 };

function reducer(state: State, action: Action): State {
  switch (action.type) {
    case 'add':
      return { items: [...state.items, action.item], history: [...state.history, action.type] };
    case 'remove':
      return { items: state.items.filter((item) => item.id !== action.id), history: [...state.history, action.type] };
    case 'quantity':
      return {
        items: state.items.map((item) => (item.id === action.id ? { ...item, quantity: action.quantity } : item)),
        history: [...state.history, action.type],
      };
    case 'clear':
      return { items: [], history: [...state.history, action.type] };
  }
}

interface Settings {
  currency: Currency;
  compact: boolean;
  setCurrency(currency: Currency): void;
}

const SettingsContext = createContext<Settings | null>(null);

function useSettings(): Settings {
  const settings = useContext(SettingsContext);
  if (!settings) throw new Error('No settings');
  return settings;
}

function format(value: number, currency: Currency): string {
  return new Intl.NumberFormat('en-US', { style: 'currency', currency }).format(value * rates[currency]);
}

function groupBy<T, K extends PropertyKey>(values: readonly T[], key: (value: T) => K): Record<K, T[]> {
  const groups = {} as Record<K, T[]>;
  for (const value of values) {
    const group = key(value);
    (groups[group] ??= []).push(value);
  }
  return groups;
}

interface RowProps {
  item: Item;
  onRemove(id: number): void;
  onQuantity(id: number, quantity: number): void;
}

function Row({ item, onRemove, onQuantity }: RowProps) {
  const { currency, compact } = useSettings();
  const change = (event: ChangeEvent<HTMLInputElement>) => onQuantity(item.id, Number(event.target.value));
  return (
    <tr className={compact ? 'compact' : undefined}>
      <td>{item.name}</td>
      <td>{item.tags.join(', ')}</td>
      <td>
        <input type="number" min={0} value={item.quantity} onChange={change} />
      </td>
      <td>{format(item.price * item.quantity, currency)}</td>
      <td>
        <button onClick={() => onRemove(item.id)}>Remove</button>
      </td>
    </tr>
  );
}

function Form({ onAdd }: { onAdd(item: Item): void }) {
  const [name, setName] = useState('');
  const [price, setPrice] = useState(0);
  const next = useRef(1);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    onAdd({ id: next.current++, name, price, quantity: 1, tags: name.split(' ') });
    setName('');
  };
  return (
    <form onSubmit={submit}>
      <input value={name} onChange={(event) => setName(event.target.value)} />
      <input type="number" value={price} onChange={(event) => setPrice(Number(event.target.value))} />
      <button type="submit" disabled={!name}>
        Add
      </button>
    </form>
  );
}

function Summary({ items }: { items: readonly Item[] }) {
  const { currency } = useSettings();
  const total = useMemo(() => items.reduce((sum, item) => sum + item.price * item.quantity, 0), [items]);
  const groups = useMemo(() => groupBy(items, (item) => item.tags[0] ?? 'other'), [items]);
  return (
    <section>
      <h2>Total {format(total, currency)}</h2>
      <p>{total.toFixed(2)}</p>
      <ul>
        {Object.entries(groups).map(([tag, group]) => (
          <li key={tag}>
            {tag}: {group.length}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Provider({ children }: { children: ReactNode }) {
  const [currency, setCurrency] = useState<Currency>('USD');
  const settings = useMemo<Settings>(() => ({ currency, compact: false, setCurrency }), [currency]);
  return <SettingsContext.Provider value={settings}>{children}</SettingsContext.Provider>;
}

export default function App() {
  const [state, dispatch] = useReducer(reducer, { items: [], history: [] });
  const [count, setCount] = useState(0);
  const items = state.items;
  useEffect(() => {
    document.title = `${items.length} items`;
  }, [items.length]);
  const remove = useCallback((id: number) => dispatch({ type: 'remove', id }), []);
  const quantity = useCallback((id: number, value: number) => dispatch({ type: 'quantity', id, quantity: value }), []);
  // Two deliberate mistakes, whose diagnostics both runs must report alike.
  const wrong: number = 'count';
  dispatch({ type: 'rename', id: 1 });
  return (
    <Provider>
      <main>
        <button onClick={() => setCount((value) => value + 1)}>Clicked {count}</button>
        <Form onAdd={(item) => dispatch({ type: 'add', item })} />
        <table>
          <tbody>
            {items.map((item) => (
              <Row key={item.id} item={item} onRemove={remove} onQuantity={quantity} />
            ))}
          </tbody>
        </table>
        <Summary items={items} />
        <p>{state.history.join(' ')}</p>
        <p>{wrong}</p>
      </main>
    </Provider>
  );
}
