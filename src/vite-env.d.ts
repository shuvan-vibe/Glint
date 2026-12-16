/// <reference types="vite/client" />

declare module 'mammoth/mammoth.browser' {
  interface MammothImage {
    contentType: string;
    readAsBase64String(): Promise<string>;
  }
  interface MammothResult {
    value: string;
    messages: Array<{ type: string; message: string }>;
  }
  interface MammothModule {
    convertToHtml(
      input: { arrayBuffer: ArrayBuffer },
      options?: { convertImage?: unknown }
    ): Promise<MammothResult>;
    images: {
      imgElement(
        cb: (image: MammothImage) => Promise<{ src: string }>
      ): unknown;
    };
  }
  const mammoth: MammothModule;
  export default mammoth;
}
