import { filesize } from 'filesize';

export const megabytes = (bytes: number) => filesize(bytes, { standard: 'jedec', round: 0, exponent: 2 });
