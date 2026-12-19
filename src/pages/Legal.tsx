import { useState } from "react";
import { ShieldAlert } from "lucide-react";
import { Button, Modal } from "../ui";

/** Shown when Palm starts, until the user turns it off: Palm never provides the game. */
export function Legal({ onClose }: { onClose: (hide: boolean) => void }) {
  const [hide, setHide] = useState(false);
  return (
    <Modal
      title="开始之前"
      glass
      wide
      onClose={() => onClose(hide)}
      foot={
        <>
          <label className="check">
            <input type="checkbox" checked={hide} onChange={(e) => setHide(e.target.checked)} />
            Palm 启动时不再显示
          </label>
          <Button kind="main" data-focus onClick={() => onClose(hide)}>
            我明白了
          </Button>
        </>
      }
    >
      <div className="legal">
        <p className="lead-in">
          <ShieldAlert size={22} aria-hidden />
          <b>Palm 不包含 GTA VI，也绝不会向你提供其文件的访问途径。</b>
        </p>
        <ul>
          <li>游戏文件需由你自备，来自你合法拥有的副本。Palm 只会把模组安装到你选择的文件夹中。</li>
          <li>Palm 从不包含、下载、分享或链接到游戏文件或游戏副本，也不会提供获取它们的任何帮助。</li>
          <li>Palm 不会解锁付费内容，也不会绕过任何购买。</li>
          <li>模组由其他人制作。安装风险由你自行承担，请保持存档备份。</li>
          <li>
            Palm 是一个独立的粉丝自制工具，并非由 Rockstar Games 或 Take-Two Interactive 制作、认可或支持。「Grand Theft Auto」及其相关名称归
            其权利人所有。
          </li>
        </ul>
        <p className="tip">
          <b>建议：</b>当 GTA VI 官方 PC 版发售后，你也可以配合自己购买的副本使用 Palm。这是我们推荐的使用模组方式。
        </p>
      </div>
    </Modal>
  );
}
