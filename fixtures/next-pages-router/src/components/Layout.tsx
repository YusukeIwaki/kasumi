import Link from "next/link";
import { useRouter } from "next/router";
import { type FormEvent, type ReactNode, useState } from "react";
import styles from "../styles/Layout.module.css";

export function Layout({ children }: { children: ReactNode }) {
  const router = useRouter();
  const [keyword, setKeyword] = useState("");
  const submit = (event: FormEvent) => {
    event.preventDefault();
    void router.push({ pathname: "/search", query: { q: keyword } });
  };
  return (
    <div className={styles.page}>
      <header className={styles.header}>
        <Link href="/" className={styles.logo} aria-label="Kiji | 技術メモの置き場">
          Kiji
        </Link>
        <form role="search" className={styles.search} onSubmit={submit}>
          <input
            type="search"
            aria-label="記事をさがす"
            placeholder="記事をさがす..."
            value={keyword}
            onChange={(event) => setKeyword(event.target.value)}
          />
        </form>
      </header>
      <main className={styles.main}>{children}</main>
      <footer className={styles.footer}>
        <nav aria-label="フッター">
          <ul>
            <li>
              <Link href="/">トップ</Link>
            </li>
            <li>
              <Link href="/search">検索</Link>
            </li>
          </ul>
        </nav>
      </footer>
    </div>
  );
}
