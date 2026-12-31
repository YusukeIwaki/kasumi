import type { GetServerSideProps } from "next";
import Head from "next/head";
import Link from "next/link";
import { useRouter } from "next/router";
import { type FormEvent, useEffect, useState } from "react";
import { ArticleCard } from "../components/ArticleCard";
import { type ArticleSummary, search } from "../lib/articles";
import styles from "../styles/Search.module.css";

interface Props {
  keyword: string;
  count: number;
}

export const getServerSideProps: GetServerSideProps<Props> = async ({ query }) => {
  const keyword = String(query.q ?? "").trim();
  return { props: { keyword, count: search(keyword).length } };
};

export default function Search({ keyword, count }: Props) {
  const router = useRouter();
  const [input, setInput] = useState(keyword);
  const [articles, setArticles] = useState<ArticleSummary[] | null>(null);

  useEffect(() => setInput(keyword), [keyword]);
  useEffect(() => {
    setArticles(null);
    if (!keyword) return;
    const controller = new AbortController();
    fetch(`/api/search?q=${encodeURIComponent(keyword)}`, { signal: controller.signal })
      .then((response) => response.json())
      .then((body: { articles: ArticleSummary[] }) => setArticles(body.articles))
      .catch(() => {});
    return () => controller.abort();
  }, [keyword]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    void router.push({ pathname: "/search", query: { q: input } });
  };

  return (
    <>
      <Head>
        <title>{keyword ? `${keyword} の検索結果 | Kiji` : "検索 | Kiji"}</title>
      </Head>
      <form className={styles.form} onSubmit={submit}>
        <input
          type="text"
          aria-label="キーワード"
          placeholder="キーワードを入力..."
          value={input}
          onChange={(event) => setInput(event.target.value)}
        />
      </form>
      <p className={styles.hint}>空白で区切ると、すべての語を含む記事をさがします。</p>
      {keyword && (
        <>
          <nav className={styles.tabs} aria-label="検索結果の種類">
            <Link href={{ pathname: "/search", query: { q: keyword } }} aria-current="page">
              記事<span className={styles.count}>{count}</span>
            </Link>
          </nav>
          {articles === null ? (
            <p className={styles.empty} role="status">
              検索しています...
            </p>
          ) : articles.length === 0 ? (
            <p className={styles.empty}>{keyword} の検索結果が見つかりませんでした</p>
          ) : (
            <div className={styles.list}>
              {articles.map((article) => (
                <ArticleCard key={article.slug} article={article} />
              ))}
            </div>
          )}
        </>
      )}
    </>
  );
}
