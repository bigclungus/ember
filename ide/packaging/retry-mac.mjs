// Only the trusted default branch runs this watcher. A retry runs the original
// job at the original revision, with its original permissions and dependencies.
import { execFileSync } from 'node:child_process';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

export async function watch(id, api, wait) {
  const path = 'actions/runs/' + id;
  const delays = [60, 240, 600];
  for (const [index, seconds] of delays.entries()) {
    const attempt = index + 1;
    // A bot-triggered retry may not trigger another workflow_run. Follow the
    // original run until a runner starts, or GitHub cancels allocation again.
    let run = api(path);
    for (let poll = 0; poll < 25 && run.status !== 'completed'; poll++) {
      if (run.run_attempt !== attempt) return;
      const mac = api(path+'/attempts/'+attempt+'/jobs').jobs.find(j => j.name === 'macos-arm64');
      if (mac?.steps.length) return;
      await wait(60);
      run = api(path);
    }
    if (run.status !== 'completed' || run.run_attempt !== attempt) return;
    const job = api(path+'/attempts/'+attempt+'/jobs').jobs.find(j => j.name === 'macos-arm64');
    if (!job || job.conclusion !== 'cancelled' || job.runner_id !== 0 || job.steps.length) return;
    const annotations = api('check-runs/'+job.id+'/annotations');
    if (!annotations.some(a => a.message.includes('job was not acquired by Runner of type hosted'))) return;
    console.log('No Mac runner assigned to job '+job.id+'. Retrying in '+seconds+' seconds.');
    await wait(seconds);
    run = api(path);
    if (run.status !== 'completed' || run.run_attempt !== attempt) return; // manual retry
    api('actions/jobs/'+job.id+'/rerun', 'POST');
    if (attempt < delays.length) {
      // The REST endpoint accepts the retry before the attempt number changes.
      for (let i = 0; i < 12; i++) {
        if (api(path).run_attempt !== attempt) break;
        await wait(5);
      }
    }
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const id = process.env.RUN_ID;
  if (!/^\d+$/.test(id)) throw Error('Invalid workflow run ID');
  await watch(id, (path, method = 'GET') => {
    const result = execFileSync('gh',['api','--method',method,'repos/'+process.env.GITHUB_REPOSITORY+'/'+path],{encoding:'utf8'});
    return result.trim() ? JSON.parse(result) : undefined;
  }, seconds => sleep(seconds*1000));
}
