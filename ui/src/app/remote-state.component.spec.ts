import { remoteView } from './remote-state.component';

describe('remoteView', () => {
  it('starts the reason it shows with a capital', () => {
    const why = "this remote's token is missing from the keychain";
    expect(remoteView({ state: 'offline', error: why })).toEqual({
      text: "Offline. This remote's token is missing from the keychain",
      dot: 'err',
      act: 'edit',
    });
  });
});
