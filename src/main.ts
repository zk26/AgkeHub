import { createApp } from "vue";
import { createRouter, createWebHashHistory } from "vue-router";
import App from "./App.vue";
import "./styles/main.css";
import DashboardView from "./views/DashboardView.vue";
import AccountsView from "./views/AccountsView.vue";
import CreditsView from "./views/CreditsView.vue";
import CheckinView from "./views/CheckinView.vue";
import ToolsView from "./views/ToolsView.vue";
// WidgetView 已移除：桌面小组件改为原生 Win32 窗口（widget_native.rs）
import AboutView from "./views/AboutView.vue";
import TasksView from "./views/TasksView.vue";
import LogsView from "./views/LogsView.vue";
import SettingsView from "./views/SettingsView.vue";

const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    { path: "/", name: "dashboard", component: DashboardView },
    { path: "/accounts", name: "accounts", component: AccountsView },
    { path: "/credits", name: "credits", component: CreditsView },
    { path: "/checkin", name: "checkin", component: CheckinView },
    { path: "/tools", name: "tools", component: ToolsView },
    { path: "/tasks", name: "tasks", component: TasksView },
    { path: "/logs", name: "logs", component: LogsView },
    { path: "/settings", name: "settings", component: SettingsView },
    { path: "/about", name: "about", component: AboutView },
  ],
});

createApp(App).use(router).mount("#app");
