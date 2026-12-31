import type { GetServerSideProps } from "next";
import Head from "next/head";
import Link from "next/link";
import { useState } from "react";
import { formatDate } from "../../../components/ArticleCard";
import { ARTICLES, type Article } from "../../../lib/articles";
import styles from "../../../styles/Article.module.css";

interface Props {
  article: Article;
}

export const getServerSideProps: GetServerSideProps<Props> = async ({ params }) => {
  const article = ARTICLES.find(
    ({ username, slug }) => username === params?.username && slug === params?.slug,
  );
  return article ? { props: { article } } : { notFound: true };
};

export default function ArticlePage({ article }: Props) {
  const [liked, setLiked] = useState(false);
  return (
    <article>
      <Head>
        <title>{`${article.title} | Kiji`}</title>
      </Head>
      <header className={styles.header}>
        <div className={styles.emoji} aria-hidden="true">
          {article.emoji}
        </div>
        <h1 className={styles.title}>{article.title}</h1>
        <div className={styles.meta}>
          <span>{article.author}</span>
          <span>
            <time dateTime={article.publishedAt}>{formatDate(article.publishedAt)}</time>に公開
          </span>
        </div>
      </header>
      <div className={styles.columns}>
        <section className={styles.body}>
          <ul className={styles.topics} aria-label="トピック">
            {article.topics.map((topic) => (
              <li key={topic}>
                <Link href={{ pathname: "/search", query: { q: topic } }}>{topic}</Link>
              </li>
            ))}
          </ul>
          <div className={styles.content} dangerouslySetInnerHTML={{ __html: article.bodyHtml }} />
        </section>
        <aside className={styles.side}>
          <h2>目次</h2>
          <ol>
            {article.toc.map(({ id, text }) => (
              <li key={id}>
                <a href={`#${id}`}>{text}</a>
              </li>
            ))}
          </ol>
          <button
            type="button"
            className={styles.like}
            aria-pressed={liked}
            onClick={() => setLiked(!liked)}
          >
            いいね <span>{article.liked + (liked ? 1 : 0)}</span>
          </button>
        </aside>
      </div>
    </article>
  );
}
