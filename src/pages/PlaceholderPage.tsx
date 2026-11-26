type Props = {
  title: string;
  phase: string;
  description: string;
  dependencies: string[];
};

/** Explicitly unimplemented view. It never fakes backend data or execution. */
export default function PlaceholderPage({ title, phase, description, dependencies }: Props) {
  return (
    <section className="placeholder-page">
      <header className="page-header">
        <div>
          <p className="page-eyebrow">{phase}</p>
          <h1>{title}</h1>
          <p className="page-description">{description}</p>
        </div>
      </header>
      <section className="panel placeholder-panel">
        <p className="panel-eyebrow">本阶段未实现</p>
        <h2>此页面还没有接入后端能力</h2>
        <p>
          这里不会显示假数据、不会执行命令、不会读取终端输出。只有对应 Rust 命令完成并通过契约测试后，
          这个页面才会接入真实状态。
        </p>
        <h3>依赖的契约命令</h3>
        <ul className="placeholder-dependencies">
          {dependencies.map((dependency) => (
            <li key={dependency}><code>{dependency}</code></li>
          ))}
        </ul>
      </section>
    </section>
  );
}
