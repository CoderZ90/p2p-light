import { Moon, Sun } from 'lucide-react';

export default function ThemeSwitch() {
    function toggle(event) {
        const root = document.documentElement;
        const theme = root.dataset.theme === 'light' ? 'dark' : 'light';
        const applyTheme = () => {
            root.dataset.theme = theme;
        };
        if (
            document.startViewTransition &&
            !matchMedia('(prefers-reduced-motion: reduce)').matches
        ) {
            const box = event.currentTarget.getBoundingClientRect();
            root.style.setProperty(
                '--origin-x',
                box.left + box.width / 2 + 'px',
            );
            root.style.setProperty(
                '--origin-y',
                box.top + box.height / 2 + 'px',
            );
            document.startViewTransition({
                update: applyTheme,
                types: ['appearance'],
            });
        } else {
            applyTheme();
        }
        try {
            localStorage.setItem('airmesh-showcase-theme', theme);
        } catch {}
    }
    return (
        <button className="theme" onClick={toggle}>
            <span className="to-light">
                <Sun />
                <span className="sr">Switch to light mode</span>
            </span>
            <span className="to-dark">
                <Moon />
                <span className="sr">Switch to dark mode</span>
            </span>
        </button>
    );
}
