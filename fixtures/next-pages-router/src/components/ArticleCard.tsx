import Link from "next/link";
import type { ArticleSummary } from "../lib/articles";
import styles from "../styles/Search.module.css";

export const formatDate = (iso: string) => iso.slice(0, 10).replaceAll("-", "/");

export function ArticleCard({ article }: { article: ArticleSummary }) {
  const path = `/${article.username}/articles/${article.slug}`;
  return (
    <article className={styles.card}>
      <Link href={path} className={styles.emoji} aria-hidden="true" tabIndex={-1}>
        {article.emoji}
      </Link>
      <div className={styles.cardBody}>
        <Link href={path}>
          <h2 className={styles.cardTitle}>{article.title}</h2>
        </Link>
        <div className={styles.cardMeta}>
          <span>{article.author}</span>
          <time dateTime={article.publishedAt}>{formatDate(article.publishedAt)}</time>
          <span aria-label="いいねされた数">{`♥ ${article.liked}`}</span>
        </div>
      </div>
    </article>
  );
}
