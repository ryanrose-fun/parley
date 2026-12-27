// Server-side Node.js 22+. One role key per client. All amounts in pence.
export function parley(key) {
  if (!/^pc_test\.[0-9a-f]{32}\.[0-9a-f]{64}\.[0-9a-f]{64}$/.test(key))
    throw Error('A sandbox role key is required')
  async function request(path, body, method = body === undefined ? 'GET' : 'POST') {
    const response = await fetch('https://parley-sandbox.westernroseglobal.workers.dev/v1' + path, {
      method, redirect: 'error', signal: AbortSignal.timeout(15000),
      headers: {Authorization: 'Bearer ' + key, 'Content-Type': 'application/json'},
      body: JSON.stringify(body)
    })
    const data = await response.json()
    if (response.status !== 200) {
      const code = /^[a-z_]{1,80}$/.test(data?.error) ? data.error : 'unexpected_response'
      throw Object.assign(Error('Parley HTTP ' + response.status + ' / ' + code), {code, status: response.status})
    }
    return data
  }
  return {
    identity: () => request('/session/me'),
    policy: () => request('/policies/me'),
    quote: amount_pence => request('/quote', {amount_pence}),
    trade(buyer, seller, id) {
      if (![buyer,seller].every(x => typeof x === 'string' && /^[a-f0-9]{32}$/.test(x))
          || buyer === seller || typeof id !== 'string' || !/^net-[a-z0-9_-]{1,60}$/.test(id))
        throw Error('Expected two distinct workspace IDs and a net- order ID')
      const path = '/trades/' + buyer + '/' + seller + '/' + id
      return {
        accept: arbitrator_workspace => request(path + '/actions', {action:'accepted',arbitrator_workspace}),
        dispute: note => request(path + '/actions', {action:'disputed',note}),
        caseFile: () => request(path + '/dispute'),
        vote: (outcome,reason) => request(path + '/votes',{outcome,reason}),
        review: () => request(path + '/reviews'),
        sign: (seq,choice) => request(path + '/reviews',{seq,choice}),
        nominate: arbitrator_workspace => request(path + '/nominate',{arbitrator_workspace}),
        arbitration: () => request(path + '/arbitration'),
        award: (outcome,reason) => request(path + '/arbitration',{outcome,reason}),
        propose: terms => request(path, {...terms,buyer:'cake-buyer',seller:'peer-' + seller}, 'PUT'),
        read: () => request(path),
        check: action => request(path + '/check', {action}),
        act: (action, note) => request(path + '/actions', {action,note}),
        verify: (submission, facts) => request(path + '/verify', {submission,facts}),
        receipt: () => request(path + '/settlement')
      }
    },
    order(id) {
      if (typeof id !== 'string' || !/^[a-z0-9_-]{1,64}$/.test(id)) throw Error('Invalid order ID')
      const path = '/agreements/' + id
      return {
        propose: terms => request(path, terms, 'PUT'),
        read: () => request(path),
        check: action => request(path + '/check', {action}),
        act: (action, note) => request(path + '/actions', {action, note}),
        verify: (submission, facts) => request(path + '/verify', {submission, facts}),
        receipt: () => request(path + '/settlement'),
        timeline: () => request(path + '/timeline')
      }
    }
  }
}
