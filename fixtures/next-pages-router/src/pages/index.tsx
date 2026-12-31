import Head from "next/head";
import Link from "next/link";

export default function Home() {
  return (
    <>
      <Head>
        <title>Kiji</title>
      </Head>
      <h1>技術メモの置き場</h1>
      <p>
        キーワードで<Link href="/search">記事をさがす</Link>ことができます。
      </p>
    </>
  );
}
