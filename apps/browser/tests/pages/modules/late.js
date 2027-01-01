(globalThis.steps ??= []).push("late");
const value = await new Promise(done => Promise.resolve().then(() => done("waited")));
(globalThis.steps ??= []).push("late done");
export default value;
