export type GuideImage = {
  src: string
  alt: string
  label?: string
}

export type GuideStep = {
  id: string
  title: string
  action?: string
  images: GuideImage[]
}
